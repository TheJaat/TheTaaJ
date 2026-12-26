# swap-limits-1 (K290, K288, M5): swap's budget per process (an account), and a full disk's pages given back - and not sent again

*Journal entry · MaK-WSL, 2026-12-25. On main (831046758); TheKernel swap-limits-1 on its main (e5ffca9). TheKernel: abi (`call::MEMORY_SAME_ACCOUNT`, 115), ipc.rs and syscall.rs (the call), account.rs (its right and its host test, Bug 10), memory_object.rs, ipc.rs and reclaim.rs (a give-back holds its object from reclaim for a second, Bug 5), `kernel64/scripts/swaplimit-test.sh` (new). TheTaaJ: `swapkeep` (`budget`, `disk`, `kept` (Bug 9), their tests), swapd, `taaj::memory_same_account`, swapcheck (`two`, `fill`) and its manifest, `fuzz/src/bin/swap_protocol.rs` (new), `user/src/bin/fuzz.rs` (NUMBERS), servicefile (`swap.` guarded), the Makefile (`swaplimit64-test`, `aarch64-swaplimit-test`), rows K288 and K290.*

## Why

**K290.** swapd's limits counted sessions: 256 sessions, 64 pieces each and 256 in all, and half the file a session. A session costs a program nothing - one request on "swap" - so a program could open two and keep the whole file: 1 GiB of the disk written at no cost in memory (the pages it sent were frames the kernel freed). Every other program's heap then got FULL and took reserved memory. The row asked for a budget per program, and thought it had to wait for the registry to tell programs apart to swapd (K286, a namespace's own channel).

**K288.** k288-1 (TheJat-WSL) built the hard part: a write refused for good gives the waiting pages back to their objects, the kernel taking a page only if no later STORE of it is on its way. Left: a boot test of a full disk, and the pages kept a second longer than they need be - given back only at the next second's retry, while the kernel counted their frames as freed.

## What was there

- A heap session is opened by the program itself on "swap" (`HeapSession`): its heap's, and one for each `taaj::swap::Swap`. swapd cannot see who asks - the registry gives every client a copy of the same handle.
- But each piece of a session is a paged object **the program made** (memory_paged, since k289-1), counted against its maker's account - the account of the process, shared by its threads and kept across an exec. The kernel knows who pays for a piece; swapd did not.

## Design

**Who pays, from the kernel (MEMORY_SAME_ACCOUNT).** A new call, `memory_same_account(a, b)`: 1 if both objects' pages count against one account, else 0 (also when either counts against none). It takes a handle to a memory object, a pager's too (as MEMORY_SIZE), with WRITE on both (Bug 10; first written with no right needed). It says only "the same or not": no number naming an account leaves the kernel, so nothing of the kernel's addresses, nor how many programs there are, is shown. That is all swapd needs, and the smallest change to the kernel: `ipc::memory_same_account` reads the existing `MemoryObject::account()` and compares the two `Arc`s. Nothing in memory_object.rs, account.rs or the pager changes (TheJat-WSL's - see "For TheJat-WSL").

Not the registry: a namespace is not a program (a service's children share one, and the shell's), and K286's second step is not needed for this.

**A budget per process, not per program (Bug 8).** An account is a process's: an exec keeps it, but every process started gets one of its own (`process.rs`, the load: `Account::new` unless it is an exec). So "program" in swapd's words means a process. One process's sessions share its budget; a program that starts children gives each a budget of its own - left open (below).

**Owners (`swapkeep::budget`).** swapd groups the pieces it holds into owners as each is registered:

- `Budgets::admit(bytes, same)` asks `same(owner)` of each owner in turn - swapd's `same_program` calls MEMORY_SAME_ACCOUNT on the new piece and one piece of that owner (the next one if that object has gone: PeerClosed). The first that answers yes is the piece's owner; none, a new owner.
- The piece is taken if the owner's bytes stay within the budget, and its bytes counted; otherwise FULL, and nothing is counted. A program with no piece yet asking for more than the whole budget makes no owner (swapd keeps no handle of a refused piece, so nothing would be left to ask about).
- A piece given back (its session ended) gives its bytes back; the owner goes with its last piece. An owner with no pieces has spent nothing, so forgetting it loses nothing.
- One refusal said per owner ("a program asked for more swap than its budget ..."), again only after a piece of it was taken.
- A kernel without the call (UnknownCall) makes each piece an owner of its own, said once: in effect no budget, only the file's own limit. swapd and the kernel are built together, so that is a kernel booted by hand.

Per piece, not per session: a session's handles can be passed on, and the piece's maker is who pays. So a session shared by two programs counts each one's pieces against its own budget.

**The budget.** `swapkeep::budget::limit(file, share, cap, page)`: `share` percent of the file's most (FILE_MAX or the volume, whichever is smaller), never past `cap`, in whole pages, with no overflow. Defaults: 50% (what one session could keep before, so a program that used one session loses nothing) and 512 MiB (with the file's 1 GiB the share is the smaller; the cap holds if FILE_MAX grows or the share is raised). Settings: `swap.program-share` (1-100) and `swap.program-max` (MiB, 1 to FILE_MAX's), read from /etc/settings when swapd starts - from the file, not asked of settingsd: swapd starts early, and a heap of settingsd's may be in swap, so asking it could wait on itself. A value that is not a number in range is said and the default taken. Both are **guarded** (`servicefile::settings::GUARDED_PREFIXES` gains `swap.`): changed only on settings.admin, an administrator's session - a terminal or display broken into (they hold settings.change) could otherwise raise the share to 100 and undo the budget. swapd says the budget at its start: `[swapd] each program may keep 256 MiB of it (50% of the file, 512 MiB at most), in all its sessions`.

Over the budget, a program's next piece is answered FULL: its heap takes reserved memory, as at any FULL, and meets the kernel's limits and memd there - the normal answer to memory pressure, never a hang. `Swap::new` returns OutOfMemory.

`SESSION_BYTES_MAX` is gone: a session's bytes are its program's.

**The disk's state (`swapkeep::disk`).** k288-1's two flags, `failing` and `refusing`, and what changes them, moved out of swapd into a small state machine the host tests drive: `wrote(All | Passing | Lasting)`, `nothing_waits(room)`, and what each says and does. The rules are k288-1's, kept:

- a failure that may pass (the file service restarting, busy) is retried each second, never given back, and new pieces are still taken;
- a refusal for good (the disk full, a disk error, read-only) makes swap full: what waits is given back, no new piece is taken;
- it ends when a write is taken, or - nothing waiting - when the volume says it is writable with 1 MiB free (asked each second).

Two changes:

1. While swap is full, a failure that may pass (a file service restarting meanwhile) still gives back: the disk is no less full. Before, only a lasting refusal's try did.
2. **Given back at once.** While swap is full, the pages a turn of STOREs brings are given back at the end of that turn, not at the next second's try. Until then the kernel counts their frames as freed while swapd's heap holds the same bytes: memory looks found that is only moved, and memd's answer to a real shortage comes up to a second late for each batch. Not when the last give-back left pages for want of memory (`short`): giving more back would be refused too, a call each, so they wait for the second's try.

## Bugs

1. **One program could keep the whole swap file in two sessions (K290).**
   - Evidence: the row's reading of swapd (SESSION_BYTES_MAX = FILE_MAX / 2, per session), and the new boot test's step: `swapcheck two 140` asks 140 MiB twice, in two sessions, 280 MiB of a 512 MiB disk.
   - Cause: limits counted sessions, which cost nothing.
   - Fix: the budget per program (Design).
   - Proof: the host tests `two_sessions_of_one_program_share_its_budget` and `no_program_keeps_more_than_its_budget_in_any_order`; the boot test (Tests).
2. **A full disk's pages waited a second in swapd for nothing (K288's rest).** Found reading k288-1's code: `serve` does not write while writes fail, so a STORE read during a refusal waited for `main`'s timer to be given back.
   - Fix: given back at the end of the turn (Design, change 2).
   - Proof: `a_full_disk_gives_back_takes_no_piece_and_ends_when_written_or_freed`, and the mutant that drops `short`'s check, caught.
3. **A file service restarted during a refusal stopped the give-back until the next lasting refusal.** Found writing the state's tests: `Passing` while refusing gave nothing back.
   - Fix: `then.give_back = self.refusing` after any failure.
   - Proof: the same test, its "a restart of the file service meanwhile" step; its mutant caught.
4. **The call's number.** First written as 108; the other branches of TheKernel already use 108 (k100-weight-1), 109 (k45-k253-1), 110 (k88-restart-1's MEMORY_ATTACH, mail 459) and 112-113 (k251-regs-1). Found by reading every branch's abi before the first boot; then 111. Moved again to 115 before the push: TheJat-WSL's mail 480 says 111 goes to its unpushed k251-rings-1 and 114 is held for its j79 lane, so 111 would have collided with a branch no abi read could see. `fuzz`'s NUMBERS raised to 120 (it must stay past `call::LAST` + 4). Proof: abi's tests (`call::LAST` 115), both cargo checks, `user64`/`user-aarch64` with no warnings and `swaplimit64-test` again, after the move.

5. **A full disk made swap a loop: the kernel sent pages, swapd gave them back, for ever (K288, found by the first boot of swaplimit64-test).**
   - Evidence: the boot's full-disk step. `swapcheck 120` (the test's first form) started on a disk `swapcheck fill` had filled (303 MiB); swapd said the disk would not take pages and began giving back. Four minutes later the kernel had sent 3 903 731 pages to their pagers (`[memory] memory short: 0 clean pages ... 3903731 sent to their pagers first`), swapd had said "64 pages given back" 59 825 times, and swapcheck 120 had neither finished nor been ended. The boot was stopped by hand.
   - Cause: k288-1's row named it ("the kernel goes on sending STOREs to a swap that gives them back"), but its cost was more than "nothing gained": reclaim frees a frame by sending its page; swapd gives it back at once (or within a second, as k288-1 did - the same loop, slower), taking a frame again; memory never runs out for good, so no toucher ever waits long enough for memd, and the program is neither served nor ended. MEMORY_SUPPLY even makes room for each give-back by reclaiming first (`reclaim::make_room`), which sends more.
   - Fix, in the kernel (the smallest there is - see "For TheJat-WSL"): `Paged::held_until`, a tick. A give-back the kernel takes holds the object for a second (`Paged::hold`, in `ipc::memory_supply`), and reclaim passes held swap objects over (`reclaim.rs`). With nothing to send, the shortage is real and memd's answer comes. No call ends a hold: once swapd keeps pages again it gives none back, and the hold runs out within the second. Also in swapd: the give-back said once a refusal (its count when the disk takes pages again), not each turn.
   - Proof: the second boot (Tests).

6. **The test's first form could not finish under emulation (the test's own bug).**
   - Evidence: `aarch64-swaplimit-test`'s first boot. `swapcheck two 140` and `swapcheck 64` touched 204 MiB at once on a 192 MiB machine: 16 462 pages sent in about fifteen minutes, init "late at its services" by up to 4 s, the steps far from done when the boot was stopped by hand. Alone, `aarch64-swap-test`'s 160 MiB takes 71-105 s on the same build.
   - Cause: the two working sets together thrash; under KVM it cost 94 s, under emulation more than the boot's twenty minutes.
   - Fix: `swapcheck two MIB GO` holds its first piece untouched until the file GO is there; the test writes it after `swapcheck 64` is done. The budget is shown the same way - the second session refused while the first is held, another program given swap meanwhile - with no thrash. The AArch64 boot's limit is 1800 s.
   - Proof: the boots below.
7. **The full disk's step did not always swap (the test's own bug).**
   - Evidence: `aarch64-swaplimit-test`'s second boot failed "swapd's writes to the full disk were not refused for good": `swapcheck 120` read back in 3 ticks, no page sent to swapd after the fill - the file service had given back 39 MiB of its cache, and 120 MiB fitted.
   - Fix: `swapcheck 160` on the full disk, as swap-test's step that always swaps on 192 MiB.
   - Proof: the boots below.

8. **The budget is per process, not per program: a program that starts children escapes it (TheJat-WSL's review of swap-limits-1, mail 492).**
   - Evidence: `kernel64/src/process.rs`, the load (2223-2226): `Some(requester) => Arc::clone(&requester.account)` only for an exec (`load_as`), `None => Arc::new(Account::new(pages))` for every process started. MEMORY_SAME_ACCOUNT compares accounts, so a child's pieces are "another program" to swapd: a process that starts N children gets N + 1 budgets, and K290's escape moved from sessions to processes. The journal, the row and swapd's doc said "per program".
   - Looked at: counting by something a parent and its children share. The kernel has nothing of the kind: an account keeps no parent (only the parent's limit is copied into it). Recording the parent's account in each new one, asked as "same or an ancestor", would be small in the kernel, but wrong: every program descends from init, and most from the shell or the desktop - unrelated programs started by one shell would share one budget, and the first to swap would leave the rest none. The group must be one the launcher chooses (a session's job, a service and its workers), and the kernel has no such group yet; and the brief was no new kernel call without asking.
   - Fix: said plainly instead - the journal's title and Design, K290's row, the Now row, swapd's and `swapkeep::budget`'s doc and `taaj::memory_same_account`'s say "a budget per process (an account)"; the child-process escape is under "Not done" with the fix it needs. swapd's own log lines still say "program": in TheTaaJ's docs that is a running program, a process.
   - Proof: none to run - no code changed for it.
9. **A give-back refused for want of memory set no hold: swapd's pages kept grew with no cap while the disk was full (TheJat-WSL's review, mail 492).**
   - Evidence: `ipc::memory_supply` holds an object from reclaim only when a give-back is Taken (Bug 5). One refused with OutOfMemory (the program at its limit, or no frame) sets none, swapd keeps the page (`short`), reclaim goes on sending that object's pages, and each STORE read is kept in `pending` - in swapd's memory, with nothing to bound it but swapd's own account, until swapd itself has no memory. Writes that fail and pass (the file service restarting) kept pages the same way, also uncapped.
   - Which answer the kernel takes as "stop": not FULL - it answers a new piece only (and no piece is taken while swap is full already). A STORE has no answer at all: the kernel freed the page's frame when it sent it, so swapd's copy is the only one, and cannot be refused or dropped. The kernel stops at a full channel: reclaim looks (`can_store`) before it takes a page, sends nothing to a full one, and counts itself held up (m5-swap-1); a FILL that finds the channel full sleeps a tick and asks again, killable (`process.rs`, QueueFull).
   - Fix: `swapkeep::kept` (new): at most 16 MiB of pages kept in swapd's memory (`max_pages`, four batches at least - 64 KiB pages: 256), far past a batch, so a working disk never meets it. At the cap `serve` reads no more, said once; the session's pager channel is set aside (`Session::parked`) - not watched again, so its channel fills and the kernel sends it nothing. Each second swapd tries again what it keeps (the give-back, or the write); at half the cap reading starts again (`unpark`, said once), every channel set aside watched again. Half, not one under the cap, so it does not stop and start with every page. A program whose session ends meanwhile takes its pages with it. While held up the kernel's touches wait up to 60 s (`HELD_UP_TICKS`) before they call reclaim stalled and memd answers - as for any deaf pager, never a hang.
   - Proof: the host test `pages_kept_stop_at_the_cap_and_reading_starts_again_at_half`; the fuzz target's new invariants (never more than the cap kept; stopped only while more than half kept); 7 mutants (below); the boots below. The cap is not met in a boot (at most 97 pages waited in any): it is the host tests'.
10. **MEMORY_SAME_ACCOUNT needed no right: a token said where it came from (TheJat-WSL's review, mail 492).**
   - Evidence: `ipc::memory_same_account` took both handles with `Rights(0)`. A memory object's handle stripped of its rights is often passed on as a token; with it, anyone could ask whether it was made by the same process as one of their own objects.
   - Fix: WRITE on both handles (`account::SAME_ACCOUNT_NEEDS`), AccessDenied without. WRITE because it is what a pager holds and a token does not: swapd is given each piece with WRITE and TRANSFER, the least it needs, since MEMORY_SUPPLY needs WRITE to answer a FILL; and whoever holds WRITE can already change the object's bytes, far more than learning who made it. Both handles, not only the first: the answer is as much about the second's maker. The check and the comparison moved into `kernel64::account` (`same_account_objects`, `same_account`), generic over the handle table, so the host tests check the call's refusal; `ipc::memory_same_account` uses them (the objects still let go outside the handles' lock). swapd refuses a piece whose handle lacks WRITE (asked of itself: AccessDenied) - before, it would have been taken as a kernel without the call takes one, with a budget of its own. The abi's doc and `taaj::memory_same_account`'s say so.
   - Proof: the kernel host test `same_account_is_refused_without_write` (a token with TRANSFER only, one with no right, one with READ and TRANSFER, each refused as the first and as the second; swapd's WRITE and TRANSFER answered; none the same as nothing); 5 mutants (below); the boots below.

## Tests

- `cd swapkeep && cargo test --release`: 11 pass - k288-1's 3, and 8 new:
  - `the_budget_is_a_share_of_the_file_and_never_past_the_cap` (the share, the cap, a share over 100, whole pages, no overflow at u64::MAX);
  - `two_sessions_of_one_program_share_its_budget` (a heap's piece and a Swap's, then a second session's 160 MiB refused, the rest to the byte);
  - `another_program_has_a_budget_of_its_own` (and a piece bigger than the whole budget makes no owner);
  - `pieces_given_back_give_their_bytes_back_and_the_owner_goes_with_the_last`;
  - `a_refusal_is_said_once_an_owner_until_a_piece_is_taken_again`;
  - `no_program_keeps_more_than_its_budget_in_any_order` (200 runs of 400 random steps, five programs: never past the budget, never refused when it fits, every owner one program's, the owner's bytes its program's);
  - `a_passing_failure_is_tried_again_and_takes_pieces`;
  - `a_full_disk_gives_back_takes_no_piece_and_ends_when_written_or_freed` (full, a restart meanwhile, given back, the volume looked at, room again; or a write taken).

  Already in `make kernel64-test`'s list (k288-1).
- **Mutants**, by hand, 16, all caught: the budget's `<=` as `<`; the bytes not added; not given back; an owner never forgotten; `same` not asked (every piece the first owner's); `same` never true; the share not capped at 100; no cap; a piece past the budget making an owner; the said mark never cleared; a lasting refusal not refusing; a write taken not ending it; any answer from the volume ending it; `short` not looked at; a passing failure during a refusal not giving back; pieces taken while full.
- **Fuzz**: `fuzz/src/bin/swap_protocol.rs` (new - swapd's parsers had none): `protocols::swap::Request`, `Given`, `Kept` and `abi::pager`'s header, each decoded request written back to the same bytes; then the budget and the disk's state driven by the rest of the bytes, with the host tests' invariants. `tools/fuzz.sh run 120 swap_protocol`: 120 s, coverage 119, corpus 135, no crash.
- `cd servicefile && cargo test --release`: 54 + 5 pass (the guarded names' test now with `swap.`; with `swap.` taken off the list it fails).
- `cd kernel/abi && cargo test`: 103 pass (`call::LAST`'s own test with 115).
- `cargo check --release` of kernel64 for x86_64 and AArch64: no warnings. `make user64` and `make user-aarch64`: no warnings.
- **Boots** (KVM for x86_64, AArch64 emulated; each under the test lock):
  1. `swaplimit64-test`, first (the first form of the test: `two` checked its 140 MiB twice, ten seconds apart, while `swapcheck 64` ran): the budget's half passed - `swapcheck two 140`'s second session refused ("past this program's budget", swapd's line once), `swapcheck 64` meanwhile every page right in 6205 ticks, the first's 140 MiB right twice. The full disk's half looped (Bug 5): stopped by hand.
  2. `swaplimit64-test`, with the hold (the test's first form): **passed**. The second session refused; `swapcheck 64` right in 9400 ticks while the other held its 140 MiB (right twice, 16206 and 2226 ticks); `/var/fill` filled with 304 MiB ("the file system is full"); `swapcheck 120`: swapd's 31 waiting pages refused for good and given back, said once; swapcheck 120 every page right (29 ticks: with swap held, fs's block cache gave back 38 MiB, so it fitted); the shell answered; `rm var/fill`, then "the disk has room again: new swap taken again (64 pages given back while it was full)"; `swapcheck 64` took swap again, every page right.
  3. `swap64-test` (160 MiB, and the file service killed while pages go to swap): passed. `heapswap64-test`: passed (160 MiB of heap, 9 swap pieces). `boot64-test`: passed.
  4. `aarch64-swaplimit-test`, the test's first form: stopped by hand (Bug 6).
  5. `aarch64-swap-test`: passed (swapcheck 160 in 7111 and 10507 ticks). `aarch64-heapswap-test`: passed. `aarch64-test`: all passed.
  6. `swaplimit64-test`, the test's second form (swapcheck 120 on the full disk): **passed**. The second session refused (said once); `swapcheck 64` given swap and every page right while the other held its budget (0 ticks to read back: it fitted in memory); then the held 140 MiB every page right in 989 ticks; `/var/fill` 419 MiB; `swapcheck 120` on the full disk: 64 waiting pages refused for good and given back, said once, swapcheck 120 every page right; the shell answered; after `rm var/fill` "the disk has room again: new swap taken again (97 pages given back while it was full)"; `swapcheck 64` took swap again.
  7. `aarch64-swaplimit-test`, the second form: failed - the full disk's step did not swap (Bug 7).
  8. `aarch64-swaplimit-test`, the last form (swapcheck 160 on the full disk): **passed**. The budget said (256 MiB); the second session refused, said once; `swapcheck 64` every page right while the other held its budget; the held 140 MiB every page right (2603 ticks); `/var/fill` 446 MiB; `swapcheck 160`: 64 waiting pages refused for good and given back, said once, and swapcheck ended by memd ("no memory left: 75 \"swapcheck\" ended, which had 141 MiB") - the kernel's own answer, not a hang; the shell answered; after `rm var/fill` "the disk has room again: new swap taken again (96 pages given back while it was full)"; `swapcheck 64` took swap again, every page right.
  9. `swaplimit64-test`, the last form: **passed**. The same steps: the second session refused, `swapcheck 64` right while the other held its budget, the 140 MiB right (935 ticks); `/var/fill` 425 MiB; `swapcheck 160` on the full disk: 64 pages given back, said once, swapcheck ended by memd ("no memory left: 84 \"swapcheck\" ended, which had 125 MiB"); the shell answered; room again (96 pages given back while it was full); `swapcheck 64` right.

- **After TheJat-WSL's review (mail 492), Bugs 8-10:**
  - `cd swapkeep && cargo test --release`: 12 pass (the new `pages_kept_stop_at_the_cap_and_reading_starts_again_at_half`).
  - `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu`: 769 pass (the new `account::tests::same_account_is_refused_without_write`). `cd kernel/abi && cargo test`: 103 pass.
  - **Mutants**, by hand, 12, all caught: WRITE not needed (0); the first handle's right not checked; the second's not checked; any two accounts the same; two with none the same; the cap's `>=` as `>`; reading again at one under the cap, not half; the stop never said; a stop not lasting (reading again with no `resumes`); a cap of 0 not raised; `resumes` not ending the stop; the four batches' floor gone (caught once the test had a page size where it matters: 64 KiB pages with batches of 128).
  - **Fuzz**: `tools/fuzz.sh run 120 swap_protocol`, with the cap's invariants: 120 s, coverage 556, corpus 136, no crash.
  - `cargo check` of kernel64 for x86_64 and AArch64: no warnings. `make user64 user-aarch64`: no warnings.
  - Boots, each under the test lock, one at a time:
    1. `swaplimit64-test`: **passed**. The second session refused (said once); `swapcheck 64` right while the other held its budget; the held 140 MiB right (2880 ticks); `/var/fill` 410 MiB; `swapcheck 160` on the full disk: 32 waiting pages refused for good and given back, said once, swapcheck ended by memd ("no memory left: 84 \"swapcheck\" ended, which had 125 MiB"); the shell answered; after `rm var/fill` room again (64 pages given back while it was full); `swapcheck 64` right. swapd's piece check with WRITE took every piece as before (the pieces are given with WRITE and TRANSFER).
    2. `aarch64-swaplimit-test`: **passed**. The same steps: the second session refused; the 140 MiB right (5901 ticks); `/var/fill` 456 MiB; 6 pages given back, said once; swapcheck 160 ended by memd (139 MiB); room again (38 pages given back while it was full); `swapcheck 64` right.
    3. `swap64-test`: **passed** (swapcheck 160 on 192 MiB, every page right in 14340 ticks).
    The cap was not met in any (at most 64 pages kept at once).

## Not done

- **A cap on sessions per program.** A session has no owner until its first piece (the request comes on the shared "swap" handle), so a program could still open 256 empty sessions and leave none for others. It costs it nothing but swapd's handles; a fix needs to know who asks for a session (the registry's K286 step 2, or a piece with the request).
- **A budget per program, over its children (Bug 8).** The budget is a process's account; each process a program starts has an account and a budget of its own, so a program that starts children escapes its budget by as many as it starts. The fix needs a group chosen by whoever starts them - a session's job, a service and its workers - known to the kernel and asked as MEMORY_SAME_ACCOUNT asks the account: a kernel change (the account's group, set when a child is started into it) and a decision on who chooses the group. Not the parent's account as an ancestor: every program descends from init and the shell, and would share one budget.
- **A budget per user**, over a user's many programs: the account is a process's.
- **An explicit "do not send"**: the hold (Bug 5) is a second at a time, renewed by each give-back; while swap is full the kernel still tries one round of a held object's pages a second. An explicit call would end that, at the cost of a call and of swapd remembering to undo it.
- **Stale copies** are kept until written or replaced (as k288-1 says why).
- **swapd re-attaching its objects after a restart** - `MEMORY_ATTACH` (call 110, on TheJat-WSL's k88-restart-1) is the call for it (mail 459); not built here.

## For TheJat-WSL

Two kernel changes, both small, in code that is yours (the pager, reclaim). Please look, and say if you would rather they were done otherwise - each can be replaced without touching swapd's side:

1. MEMORY_SAME_ACCOUNT (115): `ipc::memory_same_account` and its line in syscall.rs, reading `MemoryObject::account()`; since your review (mail 492) WRITE on both handles, checked by `account::same_account_objects` (with `same_account`, host-tested in account.rs - your file; say if you would rather it lived elsewhere). An object with no account (the kernel's) is never "the same".
2. The hold (Bug 5): `Paged::held_until` with `hold`/`held` in memory_object.rs (a field, two methods), set in `ipc::memory_supply` when a give-back is Taken, read in `reclaim::reclaim`. It is K288's "do not send" in its least form - a second's hold renewed by each give-back, no new call. Your k88-restart-1 also changes reclaim (pagerless objects passed over): the two `continue`s sit side by side and should merge with no more than a line's conflict. If a pager's explicit "do not send / send again" is wanted instead, swapd would call it where `Disk::wrote` says the refusal begins and ends.

## The goals

Security and reliability: no program can push every other off swap by opening sessions; a full disk costs nobody their memory, and swap comes back by itself when there is room.

## Testing note

```
make swaplimit64-test
make aarch64-swaplimit-test
make swap64-test heapswap64-test
```

Or by hand: `make run64 RUN_MEMORY=192M` on a disk of 512 MiB, then type the lines below. The budget is half the swap file, which is never bigger than the volume.

| Type | You should see |
|---|---|
| (at the start, in the log) | `[swapd] each program may keep 256 MiB of it (50% of the file, 512 MiB at most), in all its sessions` (on a 512 MiB disk) |
| `swapcheck two 140 var/go &` | `[swapd] a program asked for more swap than its budget (256 MiB, in all its sessions): refused, its heap takes other memory`, then `swapcheck: a second session's 140 MiB was refused (OutOfMemory): past this program's budget`; it then holds its first 140 MiB until var/go is written |
| `swapcheck 64` (while the first holds its budget) | `swapcheck: 64 MiB of swap memory: 16384 pages written and read back in N ticks; every page as written` |
| `write var/go now`, then `wait` | `swapcheck: 140 MiB of swap memory: 35840 pages written and read back in N ticks; every page as written` |
| `swapcheck fill var/fill` | `swapcheck: /var/fill filled with N MiB: the disk took no more (the file system is full)` |
| `swapcheck 160` | `[swapd] N pages not written: the file system is full ...`, `[swapd] the disk will not take pages (the file system is full): those waiting given back ...`, `[swapd] N pages given back to their programs (0 still waiting); more said when the disk takes pages again` - once each. Then swapcheck's line with every page right, or `"swapcheck" killed: out of memory`; never a page wrong, and the shell answers |
| `rm var/fill` | within a second or two: `[swapd] the disk has room again: new swap taken again (N pages given back while it was full)` |
| `swapcheck 64` | every page as written |

To change the budget, in an administrator's session: `setting set swap.program-share 25` (or `swap.program-max 128`; elsewhere it is refused as guarded), then restart swapd (`service kill swapd`; init starts it again) - swapd reads them as it starts.
