# sigqueue-1: a signal's info, sigqueue, and queued real-time signals

*Journal entry #1165 · M4's kernel items from the mailbox (sigwait-1's kernel request, entry 780) and K45's last piece (TheJat-WSL's mail 345). Written on MaK-WSL/sched, 2026-12-20. On named-sem-1 (4a95ecece). TheKernel: abi's `signal` module and three calls, kernel64's signals, process, ipc, threads and the new sigqueue.rs. TheTaaJ: the `taaj` crate's wrappers and fuzz (one commit, with the kernel pointer and these docs); libc's signal.c, signal.h, signals.rs, spawn.rs and clib's checks in a separate commit, for TheJat-WSL's review (libc's signal files are theirs).*

## Why

Until now the kernel carried only a signal's number and kept one pending bit per signal. So:
- an SA_SIGINFO handler was told libc's guess: `si_code` 0, `si_pid` this process's own, and 0 for SIGCHLD, whose child libc could not tell;
- `sigqueue` could not exist: there was nowhere for its value to travel;
- there were no real-time signals: `NSIG` was 32, and two sends of one signal became one.

sigwait-1 (entry 780) wrote down what the kernel had to give: a send with a value and a code, the sender's pid filled by the kernel, CLD_* codes with the child's pid for SIGCHLD, and real-time signals queued up to a per-process limit. TheJat-WSL's mail 345 asked for the SIGCHLD part, CLD_STOPPED and CLD_CONTINUED, as K45's last piece: k45-chld-1 (entry 967) sends SIGCHLD at a child's stop and continue, k45-libc-1 (entry 968) passes SA_NOCLDSTOP on, but a handler could not tell a stop from a continue or an end. The other two mailbox items of M4's line were done before this branch: a signal sent to one thread (`pthread_kill`, through `__taaj_signal_thread`) and AArch64's hwcap (hwcap-1).

## What changed

### The ABI (TheKernel's abi)

Additive: three new calls, a new struct, one optional argument. No layout an old program uses changed, and `make idl-check` is untouched (it locks the services' protocols, not the calls).

- **`signal::Info`** (32 bytes): `signal`, `code`, `pid`, `uid`, `status`, `value`. The kernel writes one at every delivery, **right above the `Context`**, at `context + CONTEXT_SIZE`. So libc's entry and the `UserFrame` code of every architecture stay as they were; only the copy to the program's stack is 32 bytes longer.
- **Codes**, Linux's numbers: SI_USER, SI_KERNEL, SI_QUEUE, SI_TIMER, SI_TKILL, CLD_EXITED to CLD_CONTINUED. `signal::may_send(code)` is the rule for a sender: only codes below 0 and not SI_TKILL, as Linux's rt_sigqueueinfo.
- **`signal::RTMIN` 34, `RTMAX` 63, `REALTIME`, `QUEUE_MAX` 64.** 63, not Linux's 64: a mask is 64 bits and bit 0 is no signal.
- **SIGNAL_QUEUE (103)**, `signal_queue(process, info)`: SIGNAL_SEND with an info.
  - To another process, `pid` and `uid` are the kernel's to fill (the sender's) and `status` is 0, whatever the info says; a code `may_send` refuses is AccessDenied. **A program cannot pass its signal off as the kernel's, a child's news, kill's, or one of the target's own threads'.**
  - To itself the info goes as it is (Linux allows the same). A program can only deceive itself, and libc needs this to hand a signal on between its threads with the info it came with.
- **SIGNAL_HOLD (104)**, `signal_hold(mask)`: the real-time signals the kernel keeps pending, undelivered. libc says which: those every thread blocks. Any bit outside `REALTIME` is InvalidArgument.
- **SIGNAL_TAKE (105)**, `signal_take(set, info, wait, expected, deadline)`: sigwaitinfo's take of a held signal, with its info. With `wait`, a FUTEX_WAIT_NS on libc's word that a held signal of `set` also ends.
- **SIGNAL_SEND** now gives SI_USER and the sender's pid. A real-time signal sent with it is queued too.
- **PROCESS_NOTIFY** takes a third argument, `id`: what the watcher calls the process. 0, which every old caller passes, means the pid.

  libc numbers its children itself (spawn.rs's `NEXT_ID`, from 2), not by the kernel's pid. So a SIGCHLD whose `si_pid` was the kernel's pid would match none of the numbers `posix_spawn` gave the program. With `id`, the kernel tells libc's own number back.

### The kernel (TheKernel)

- **`kernel64/src/sigqueue.rs`** (new, host-tested): a process's pending infos. A standard signal keeps its first info, and later sends merge into it. A real-time signal's every send is a record, kept in the order sent, at most `QUEUE_MAX` per process, with `Put::Full` past that - for a code below 0 (sigqueue, a thread's SI_TKILL); kill's SI_USER and the kernel's own are never refused (the second review, finding 8): queued past QUEUE_MAX as records of their own, up to `RECORDS_MAX` (128), and past those kept as the signal's one `overflow`, delivered after its records, as Linux queues them (the third review, finding 2: merged into the bit, a kill of a signal with records queued was lost). Fixed arrays, so nothing is allocated under the process's IrqLock. Also `awaited`, SIGNAL_TAKE's choice: the lowest signal of the set that is pending and held.
- **process.rs**:
  - `signal_infos` (an IrqLock'd queue) and `signals_blocked` (SIGNAL_HOLD's mask). **Every change to `signals_pending` is now made under that lock**, so a bit and its infos change together:
    - `decide_signal` puts the info, then sets the bit, and returns QueueFull for a full queue;
    - `drop_pending` covers SIGCONT dropping the stop signals and the reverse;
    - `take_signal` chooses and takes under the lock (it was a compare-and-swap loop on the bits alone), clearing a real-time bit only when its last record goes;
    - the exec carries the pending bits and their queue together.
  - `send_signal(target, info)` returns the queue's answer.
  - The kernel's own sends carry their news:
    - a child's end: `Info::child_ended`, CLD_EXITED with the code's low 8 bits, or CLD_KILLED with the signal - SIGSEGV for a fault, SIGKILL for process_kill, SIGPIPE for no reader, as libc's `status_of` says;
    - a stop: CLD_STOPPED with the stopping signal;
    - a continue: CLD_CONTINUED with SIGCONT;
    - the alarm: SI_KERNEL.
  - `signal_waiting` also ends a SIGNAL_TAKE wait when a held signal it waits for is pending (the thread's `awaited_signals`, set only for that wait).
- **signals.rs**: `deliver_with(frame, info, entry)` writes the context and the info in one copy. A fault's `deliver` is SI_KERNEL.
- **ipc.rs**: `signal_queue`, with `signal_target` shared with `signal`; `notify` takes `id`.
- **threads.rs**: a thread's `awaited_signals`.

### TheTaaJ

- **user/src/lib.rs** (`taaj`): `signal_queue`, `signal_hold`, `signal_take`, `process_notify_as`.
- **fuzz**: SIGNAL_QUEUE among the rare calls (it ends its child, as SIGNAL_SEND does), SIGNAL_TAKE among the waiting ones, NUMBERS 108 to 112 (its guard asks for 4 past `call::LAST`).
- **libc** (its own commit, for TheJat-WSL's review):
  - **signal.h**: SIGRTMIN 34, SIGRTMAX 63, NSIG 64; `union sigval` moved up; `siginfo_t` gains `si_value` at its end (`si_int`, `si_ptr`); SI_USER, SI_KERNEL, SI_QUEUE, SI_TIMER, SI_TKILL; `sigqueue`.
  - **signal.c**:
    - `__taaj_signal_dispatch` reads the kernel's info above the context and hands it down: `route`, `deliver`, the hand-off, the deferred set and the pending sets all carry it.
    - A hand-off sends the signal on with SIGNAL_QUEUE to itself, so the thread that runs it sees the first sender's info.
    - The signals libc keeps pending itself have their infos in `kept_infos`, a pool of entries keyed by set and signal. All of it is done with atomics, because handlers interrupt anything.
      - A standard signal's info goes in before its bit is set and comes out after its bit is cleared.
      - After TheJat-WSL's review (Bugs, "Review by TheJat-WSL"), a real-time one is a queue of its own entries, the oldest taken first, in every set libc keeps: deferred, a thread's pending and the process's pending.
      - Each entry says the thread a signal was sent to, and so does each send through the kernel (in its info's `status`). A pthread_kill's every send stays its thread's.
      - The pool has 128 entries (it had 64).
    - A send the kernel's full queue refuses is kept, and sent on at the next delivery or take (`retry_stranded`). A thread's end frees its entries, and slot 0 is given again after the main thread's pthread_exit.
    - `tell_kernel` holds (SIGNAL_HOLD) the real-time signals every thread blocks, **before** the setup, so that a program an exec started keeps them held past its setup.
    - `sigtimedwait` takes those from the kernel (SIGNAL_TAKE), and waits with SIGNAL_TAKE's wait on its `kept` word.
    - `pthread_kill` and `raise` send SI_TKILL.
    - `sigqueue` sends to itself or a child.
    - `strsignal` names the real-time signals.
  - **signals.rs / spawn.rs**: the shims, and `adopt` asks PROCESS_NOTIFY for its child's number. waitid's `SigInfo` has the new `si_value`. After the review, kill and sigqueue to a pid that is no child of this program, or to one that ended and was waited for, are ESRCH (they were EPERM). A handle the kernel no longer finds as a process is ESRCH too (it was EINVAL).
  - **threads.rs**: `__taaj_signals_wait_test`, the review's test hook (Bugs). After the second review, each thread's record keeps `signal_target` (signal.c's `__taaj_signal_target`: slot and generation), and pthread_kill sends to that.
  - **After the third review** (Bugs, "Third review"), signal.c: a thread's pending bit alone is sent on to that thread, never counted past `slots`; sigprocmask and `deliver` run what libc kept before they tell the kernel; a merged standard signal lets go the newest entry when a taker claimed its own; an entry's state and `seq` are one word, claimed exactly.
  - **After the second review** (Bugs, "Second review"), signal.c: `release_info` checks the entry's set, signal and `seq` (ABA); a thread's pending entries carry the thread's generation and a stale one is dropped at its take; a standard signal merges only into an entry sent to the same place, and a deferred one is routed entry by entry; sigtimedwait gives a held signal sent to another thread to that thread; raise and pthread_kill keep at most 64 of the 128 entries; an entry's `where`, `signal` and `to` are atomic. signals.rs: kill to itself maps the kernel's error (`send_errno`).

## Bugs

1. **Real-time signals' handlers ran newest first.** The first boot64-test with the new checks failed 2 of its 12: "5 SIGRTMIN delivered, each with its value, in order" and "SIGRTMIN+1 sent before SIGRTMIN: SIGRTMIN delivered first". The kernel's queue was right: the cap check, which takes the same queue with sigtimedwait, passed in order. So the fault was in how the deliveries met libc. It had three parts.
   - **Part 1 (found by reading, fixed first):** `tell_kernel` said the caught set (SIGNAL_SETUP) before the hold (SIGNAL_HOLD).
     - **Cause:** when `deliver` blocked the signal for its handler's run, the setup call returned to user mode while the kernel still held nothing, and the next queued send was delivered there. It was blocked by then, so libc kept it in its own set, merged.
     - **Fix:** the hold first, then the setup.
   - **Part 2 (the test):** the second check's handlers did not block each other.
     - **Cause:** SIGRTMIN+1, not blocked during SIGRTMIN's handler, may be delivered on top of it, and its handler then runs first. That is allowed: Linux delivers the lowest first and stacks the frames the same way. So it is the test that was wrong.
     - **Fix:** each real-time handler blocks both signals while it runs (sa_mask), as POSIX's own conformance tests of the order do.
   - **Part 3 (the real cause):** the second boot failed the same two checks.
     - **Cause:** `__taaj_signal_dispatch` woke `taken[signal]`'s futex at every delivery, for a hand-off that might be waiting. That wake is a system call, made before `deliver` blocks the signal for its handler. Its return to user mode is where the kernel delivers the next pending signal, so each queued send was delivered on top of the one before, before any handler ran. The handlers then ran in reverse: 4, 3, 2, 1, 0. Linux blocks the signal in the same step as it delivers it; here libc blocks it a few instructions later, and nothing in between may return to user mode.
     - **Fix:** a count of the threads waiting on `taken` (`taken_waiters`, raised before a waiter reads `taken`, so a take that does not see the count moved `taken` first). The take wakes only when the count is not 0, so the common delivery makes no system call before the block.
   - **Proof:** the third boot64-test, below.
2. **SIGCHLD's `si_pid` did not match the child's number** (the same boot: "CLD_STOPPED, then CLD_CONTINUED, with the child's pid" and "its end: CLD_KILLED" failed).
   - **Cause:** libc numbers its children itself (`NEXT_ID` from 2, spawn.rs). The kernel's `Info` had the child's kernel pid, which no program call returns.
   - **Fix:** PROCESS_NOTIFY's `id` (above). libc's `adopt` passes its number, and the kernel reports that.
   - **Proof:** the second boot64-test: both checks passed.
3. **Two of TheJat-WSL's checks expected `si_code` 0 from `raise`** (sigwait-1's "a pending SIGUSR1 taken ... SI_USER", sigmask-thread-1's "its siginfo handed on with it"). That was libc's guess. `raise` is a thread's own signal: SI_TKILL, as glibc's `raise` (tgkill) gives. Both checks now expect SI_TKILL from `raise` and SI_USER from `kill`. This is a change to TheJat-WSL's checks, for their review with the rest of the libc commit.

### Review by TheJat-WSL (mail 350)

TheJat-WSL, whose files libc's signal files are, reviewed the libc commit (f33c9fa35) and found seven faults. Each finding below has a check in clib's `signal_queues` (or `child_infos`), added in a commit of its own (51956713e) on top of f33c9fa35 with a test hook (below), so that every check could be seen to fail first.

**Evidence, all of it:** boot64-test on that commit, before the fix: `library: 11 of 701 checks failed` - exactly the 10 new checks and the one changed (the kill check of "the defaults, and kill"), no other.

**The test hook:** `__taaj_signals_wait_test(on)` in threads.rs. 1 puts the calling thread where no handler may run - the state libc's descriptor lock puts it in (`signals_wait`) - and 0 takes it out, delivering what came, as `descriptors::with` does. No descriptor operation holds the lock long enough for a test to send a thread signals while it is there. It is the only test-only code, eight lines.

**Findings 1 to 3 had one cause:** libc kept a pending real-time signal as a bit, where it needs a count or a queue. The fix is one design, described after the findings.

1. **A deferred real-time signal merged.**
   - **Evidence:** "5 SIGRTMIN deferred (inside libc's descriptor lock): 5 handlers after, each with its value, in order" failed. The thread did not block SIGRTMIN and sent itself five while held there; one handler ran, with the first value.
   - **Cause:** `__taaj_signal_dispatch` kept each in the thread's `deferred` set with `keep_in`. That set held one bit for each signal, so the second to fifth found the bit set and let their infos go. The kernel held none of them, because the thread did not block it.
   - **Fix:** a deferred real-time signal is an entry of its own in `kept_infos`. `__taaj_signal_run_waiting` routes every entry of each signal, the oldest first.
   - **Proof:** the check passed in all three boots after the fix.
2. **raise and pthread_kill of a blocked real-time signal merged.**
   - **Evidence:** "raise(SIGRTMIN) twice while blocked: two handlers once unblocked" failed: one ran.
   - **Cause:** `keep_for_thread` kept one bit for each signal in the thread's `pending`. `keep_for_process` did the same in the process's `pending`. That set is used when another thread is in a hand-off, when one is being made, and between a mask's store and `tell_kernel`.
   - **Fix:** both are queues of entries (below).
   - **Proof:** the check passed in all three boots after the fix. "and 40 raise(SIGRTMIN) while blocked: 40 handlers" (finding 5's) checks a longer queue.
3. **A queued real-time signal could run on the wrong thread.**
   - **Evidence:** "pthread_kill(T2, SIGRTMIN) twice: both run on T2" failed. T2 deferred both and then blocked SIGRTMIN. On f33c9fa35 only one was kept, which is finding 1. With finding 1's fix alone, the second goes to the process, and the process hands it to the main thread, which is the finding itself. That is the mutation check below.
   - **Cause:** `directed` was one bit for each signal on each thread, meaning "one is on its way to this thread". The first delivery cleared it, so the second was taken for a send to the process.
   - **Fix:** each send to a thread names its thread in the info the kernel carries back. `info_to` writes `TARGET_MARK | target_of(slot)` into `status`, where `target_of(slot)` is the slot and its `generation`. SI_TKILL has no status of its own, and the kernel returns a program's info to itself unchanged. `info_from` reads the mark and clears it, so a handler still sees `si_status` 0. `route` sends each delivery to the thread named in it, or drops it if that thread has ended, since the generation tells a new thread in the same slot. A deferred entry keeps its `to`. `directed` became `in_flight[NSIG]`, a count for each thread, which is all raise's wait still needs. A standard signal's arrival sets the count to 0, because every send of it still on its way has merged into it in the kernel.
   - **Proof:** the check passed in all three boots after the fix. The mutation check below shows it fails when only the deferred queue is fixed.
4. **A send that could not be repeated lost the signal.**
   - **Evidence:** "a hand-off a full queue refuses: kept, and run on the thread that would take it once there is room" failed. The test sets this up as follows:
     - the main thread defers SIGRTMIN;
     - it makes a thread that would take SIGRTMIN, blocks SIGRTMIN itself, and fills the kernel's queue with SIGRTMIN+1 (every thread blocks that one, so the kernel holds it);
     - it then lets the deferred signal go: the hand-off's resend is refused (QueueFull);
     - it takes back every SIGRTMIN+1.

     The other thread never ran SIGRTMIN. Nothing that thread did looked at its signals, so it never learnt there was one.
   - **Cause, in two places:**
     - `keep_for_thread` took the signal out of the thread's pending set to send it again, and ignored `send_to`'s error. The signal was gone, and `directed` stayed set.
     - `hand_off`'s failure path kept the signal, but ran `deliver_pending()` only on its own thread, which blocks it. The thread that would take it was not told until it next changed its mask.
   - **Fix:**
     - `send_on` keeps a refused one again, in its place in the order (its `seq`).
     - Both places mark it stranded (`stranded_slots`, `stranded_signals`).
     - `retry_stranded` sends it on wherever the kernel's queue has just given up a signal: at the end of each delivery (`__taaj_signal_dispatch`, `__taaj_signal_run_waiting`) and after sigtimedwait's SIGNAL_TAKE. A refused retry marks it again. While nothing is stranded the retry is two loads.
   - **Proof:** the check passed in all three boots after the fix. In the test, the first sigtimedwait's take made room, and the retry handed the signal to the waiting thread, value 99.
5. **`kept_infos` entries leaked.**
   - **Evidence:** "threads that ended with signals kept for them: a blocked raise after still keeps its info" failed. Eight threads, all alive at once, each ended with 12 real-time signals kept for it. On f33c9fa35 that used up all 64 entries, so the main thread's raise(SIGUSR1) got libc's guess (`si_code` 0), not SI_TKILL. "and 40 raise(SIGRTMIN) while blocked: 40 handlers" failed too.
   - **Cause:** `__taaj_signal_thread_end` freed nothing. A dead thread's entries were freed only when its slot was given again, and slot 0, the main thread's, never was.
   - **Fix:**
     - `__taaj_signal_thread_end` frees the thread's entries (`forget_infos` of its pending and deferred sets) before its slot is free. After that, a new thread given the slot may already have its own.
     - `__taaj_signal_thread_new` searches from slot 0, so the main thread's slot is given again once it has ended (pthread_exit). `__taaj_signal_thread_free` takes 0 too.
     - Something another thread keeps for the dying thread between the two is still freed when the slot is given again.
   - **Proof:** both checks passed in all three boots after the fix. With the free taken out again (the mutation below), "40 handlers" fails: the 96 leaked entries and 40 new ones are more than the 128.
   - **Not tested:** the reuse of slot 0. clib's main thread cannot pthread_exit and go on checking.
6. **sigqueue and kill gave the wrong errno for no process.**
   - **Evidence:** four checks failed: "sigqueue to a pid that is no process of its own: ESRCH", "kill to one: ESRCH", "kill to a child that ended and was waited for: ESRCH" and "sigqueue to it: ESRCH". "the defaults, and kill" also failed: it now expects ESRCH.
   - **Cause:**
     - spawn.rs answered EPERM for a number it had no child of, as if the process existed and belonged to someone else.
     - `__taaj_signal_child` mapped every kernel error to EINVAL.
     - A child that has been waited for is out of libc's list, so it was EPERM too.
   - **What the kernel returns:** `signal_target` answers InvalidHandle for a closed handle and WrongType for a handle that is not a process. `decide_signal` gives Ok for a process that has ended but not been waited for, and drops the signal there. That is Linux's answer for a zombie, and it is kept.
   - **Fix:**
     - a number that is no child of this program is ESRCH in `__taaj_signal_child` and `__taaj_signal_queue_child`. The numbers are libc's own, and no program can reach a process it was not handed, so such a number is no process it could signal.
     - `send_errno` maps InvalidHandle, WrongType and NotFound to ESRCH, and kill now uses it too.
     - QueueFull stays EAGAIN, AccessDenied EPERM, and a bad signal EINVAL.
     - TheKernel's basics.c check "kill of a process not its own: EPERM" became "kill of a pid that is no process of its own: ESRCH". This is a new kernel commit on sigqueue-1, test script only, and no kernel code changed.
   - **Proof:** all five checks passed in all three boots after the fix, and basics64-test passed.
7. **Two infos of one signal could swap.**
   - **Cause:** a standard signal's taker cleared the bit, then took whichever entry it found first. If another thread's `keep_in` added a second entry in between, the taker could take that one.
   - **Fix:**
     - every entry carries `seq`, the order it was kept in, and a taker always claims the oldest (`claim_oldest`);
     - a real-time signal has no bit: taking one is claiming its entry, in one compare-and-swap;
     - `release_info` (a merged send letting its entry go) is a compare-and-swap from kept to free. It was a plain store of 0, which could free an entry a taker had just claimed, while that taker was still copying it.
   - **What is left:** one interleaving of two concurrent sends and a take. The merged send's entry is claimed first, so the other send's entry is left with no bit. Nothing is lost: the next send of that signal sets the bit and gets that older info. An entry kept for a thread is freed at its end. Each set has at most one such entry for each signal. (Wrong: it was for good - the third review, finding 4, fixed it.)
   - **Proof:** none in a boot (it needs three threads interleaving in a few instructions); this is the reasoning.

**The queue's design** (signal.c, the comment at `kept_infos`):
- **The pool:** `kept_infos` is a pool of 128 entries (it was 64). Each entry has a state, its set (`where`), its signal, `seq`, `to` and the `siginfo_t`. Every step is atomic, as before.
- **A standard signal:** its bit in the set and one entry for its info, as before. A second send merges.
- **A real-time signal:** its entries are the truth. `take_from` claims the oldest. `realtime_kept(where)` gives the real-time signals that have entries in a set; it costs one load while the pool is empty (`kept_count`). `kept_in_set` (the bits and those signals) is what sigpending, exec's `__taaj_signal_kept`, sigtimedwait's take and `run_waiting` read.
- **A real-time signal's bit:** it means one kept with no entry free. Its info is libc's guess, later ones merge into it, and it is taken after every entry.
- **A full pool:** raise and pthread_kill are refused, EAGAIN, as Linux's queue limit refuses them. A signal the kernel has already delivered cannot be refused, so it is kept with the bit.
- **The thread a signal is for:** it is per entry (`to`), not per signal, so a thread-directed one stays its thread's.

**The open issue: "a delivery can nest before its block while a hand-off waits".** The queue does not settle it.
- **What the queue settles:** loss. Every send is now kept, wherever it is kept.
- **What it does not settle:** order. While some thread waits in a hand-off (`taken_waiters` not 0), `__taaj_signal_dispatch` still makes the `taken` wake, a system call, before `deliver` blocks the signal for its handler. The kernel may deliver the next one queued on that call's way back, so two handlers of one real-time signal can still run in reverse order.
- **Must the thread mask move to the kernel?** No. The wake can be moved after the block: `deliver` blocks the signal, with no system call, before `tell_kernel`, and paths that do not deliver could wake at the end of `route`. Then a delivery of the same signal on that call's way back finds it blocked, and keeps it in its place in the queue.
- **Status:** that is a change of its own, not made here. It is under What is still missing.

### Second review (independent, 2026-12-21)

An independent review of the rework (51956713e to 0678dc4ca) found eleven more. Each is fixed in signal.c unless said otherwise; the checks are in clib's new `signal_queues_again` (four) and in `signal_queues` (finding 7's change), and the kernel's sigqueue.rs (finding 8). Where a race cannot be forced in a boot, it says so and argues the fix.

1. **`release_info` could free a stranger's entry (ABA).**
   - **Evidence:** by reading (signal.c, `release_info` and `keep_in`'s merge). The interleaving: B puts SIGUSR1's info at entry k and is preempted before its `fetch_or`; A puts its own and sets the bit; a taker clears the bit and `claim_oldest` takes k (B's, the older) and frees it; an unrelated send, a queued real-time signal, is put at k (the lowest free); A sends SIGUSR1 again; B's `fetch_or` now sees the bit set, merges, and `release_info(k)` frees the stranger's entry. That real-time signal is lost.
   - **Cause:** the compare-and-swap from kept to claimed checked only the state, and `put_info` gives the lowest free entry again at once.
   - **Fix:** `put_info` returns the entry's `seq` too, and `release_info(entry, where, signal, seq)` looks at the entry before the claim and again after it, as `claim_oldest` does: a mismatch is not freed (and, after the claim, is put back as kept). `seq` is unique per send (a re-kept one keeps its own, and is the same send).
   - **Proof:** none in a boot: it needs B preempted between two instructions while two other sends and a take run. The argument: an entry is freed by `release_info` only if its set, signal and `seq` are B's own, and no other send ever has B's `seq`.
2. **A process-directed standard signal could be dropped.**
   - **Evidence:** clib's new check "a process's SIGUSR1 deferred beside a pthread_kill's: run after that thread ends blocking it" fails with the old merge put back (the mutation below): T defers a pthread_kill's SIGUSR1 to it, then the process's (the main thread blocks it and hands it on to T); T blocks SIGUSR1 and ends; the main thread unblocks it. No handler ran.
   - **Cause:** in the deferred set the second standard signal merged into the first entry, keeping its `to` (T). Routed later, it was kept for T alone, and went with T.
   - **Fix (the rule chosen):** a standard signal merges only into an entry sent to the same place (`keep_in`, `kept_for`). A process's send beside a thread's is an entry of its own, and `__taaj_signal_run_waiting` routes each entry of a standard signal that is there, the oldest first, so each goes where it was sent: T's to T, the process's to the process. That is what would have happened had neither been deferred, and what Linux does (a thread's and the process's pending sets are apart). The other rule offered - turn the kept entry into the process's - would run T's send on another thread. The process's set has only process sends, so there it merges always, as before.
   - **Proof:** the check passes after the fix (Tests, "After the second review"); the mutation (`kept_for` treated as always found: the old merge) fails it.
   - **A fault of the check, found by its mutation:** its first form passed under the mutation too. T started with the main thread's mask, which blocked SIGUSR1 at pthread_create (POSIX: a new thread inherits its creator's mask), so pthread_kill kept the send for T and the kill kept the other for the process: nothing was deferred, and nothing merged. T now unblocks SIGUSR1 before it defers, and the mutation fails the check.
   - **Not settled:** the kernel merges a standard signal too: pthread_kill(T, SIGUSR1) and kill(getpid(), SIGUSR1) both pending in the kernel at once are one delivery with the first's info. This is "What is still missing".
3. **A signal for an ended thread could land on the next thread in its slot.**
   - **Evidence:** by reading: `route` (and the retake, and `hand_off`'s failure path) checked `target_alive(to)`, then kept the signal in the slot's pending set. The thread could end and its slot be given to a new thread between the two; the new thread's `__taaj_signal_thread_new` had already cleared the set, so the keep landed in the new thread's.
   - **Cause:** a thread's pending entries said nothing of the thread they were kept for (`to` was TO_PROCESS).
   - **Fix:** every entry kept in a thread's pending set carries the full `to` (slot and generation). `take_from` drops an entry whose `to` is not the slot's thread now and takes the next; a standard signal's bit with only such entries was theirs and goes with them; `realtime_kept` does not show them. A standard signal sent to the thread now merges only into an entry for it (finding 2's rule), so a genuine send is never merged into a stale one. `keep_for_thread` and `send_to` take the target, not the slot.
   - **Proof:** none in a boot: the race is a slot's end and reuse between two instructions of another thread. The argument: a thread's generation is fixed for its life and moved before its slot is used again, so an entry is delivered to a thread only if it was kept for that thread.
4. **sigtimedwait took another thread's signal.**
   - **Evidence:** clib's new check "a held SIGRTMIN sent to thread T: not another thread's sigtimedwait's, T's" fails with the fix taken out (Tests, mutation A): the main thread's sigtimedwait returned the SIGRTMIN sent to T. The check sends, while every thread blocks SIGRTMIN (so the kernel holds it), the info pthread_kill gives a send to T (SI_TKILL, the mark and T's target from `__taaj_signal_target`): a program may tell itself any info.
   - **Cause:** `took_held` returned every held signal to its caller, whatever thread it was sent to.
   - **Fix:** `took_held` keeps one sent to another live thread for it (`keep_for_thread`; it blocks it, since the kernel held it), and drops one for an ended thread, as `route` does; sigtimedwait then looks again.
   - **Proof:** the check passes after the fix; T's own sigtimedwait takes it, value 77.
5. **A full pool lost sends the kernel had accepted.**
   - **Evidence:** clib's new check "raise refused past 64 kept: 5 deferred SIGRTMIN after still each run, in order" fails with the fix taken out (mutation A): raise of a blocked SIGRTMIN+2 may then keep all 128 entries, so the five SIGRTMIN deferred after have none and merge into one bit.
   - **Cause:** raise and pthread_kill (refusable: EAGAIN) could use the whole pool, and a signal the kernel has already delivered cannot be refused: it fell back to the bit, merged.
   - **Fix:** raise and pthread_kill may keep only `REFUSABLE_INFOS` (128 - 64, abi::signal::QUEUE_MAX). The limit is exact: `put_info` counts its entry in `kept_count` before it looks, and gives it back if there is none. **The bound:** the kernel holds at most QUEUE_MAX real-time sends at once, so the reserve takes a whole queue handed to libc at once - a thread deferring all the kernel held, or keeping them for a thread that blocks them - whatever raise kept before. More than that only if libc keeps signals longer than the kernel would have (a thread deferring while the queue fills again), and those fall back to the bit as before. Standard signals' entries, at most one per set and place, count too.
   - **Proof:** the check passes after the fix (raise refused at 64 or less, then 5 handlers in order).
6. **A stranded signal may wait for ever.** If the kernel's queue is full of held real-time signals that nobody takes, a hand-off's resend (or `send_on`'s) is refused every time, and `retry_stranded` runs only when the queue gives one up. Not changed here (the kernel is not changed for it): "What is still missing" says so, with the kernel fix.
7. **finding 5's check of the first review passed without the free.** Eight threads of 12 kept 96 entries, fewer than the 128. It is now 11 threads of 12 (132, more than the pool), and with raise's part of the pool (finding 5) even fewer fit.
   - **Proof:** with `__taaj_signal_thread_end`'s two `forget_infos` taken out (the mutation below), "threads that ended ...: a blocked raise after still keeps its info" and "and 40 raise(SIGRTMIN) while blocked: 40 handlers" both fail.
8. **kill could be refused.** kill(getpid(), SIGRTMIN) with the kernel's queue full returned -1, EINVAL (`__taaj_signal_self` mapped every error so), and kill of a child EAGAIN. POSIX's kill has no EAGAIN; Linux merges a kill's SI_USER past the limit (only codes other than SI_USER get EAGAIN, `__send_signal`).
   - **Evidence:** clib's new check "kill of a real-time signal with the queue full: not refused, and taken once" fails with the kernel change taken out (mutation A).
   - **Cause:** the kernel's `Queue::put` refused every real-time send past QUEUE_MAX.
   - **Fix (a kernel change):** TheKernel's sigqueue.rs, `Queue::put`: past QUEUE_MAX, a code of 0 or more (kill's SI_USER, the kernel's own) is `Merged` - its bit is set, with no record - and only codes below 0 (sigqueue's SI_QUEUE, a thread's SI_TKILL) are `Full`. `take` gives the kernel's info (SI_KERNEL) for the bit once no record of the signal is left, as it already did for an exec's carried bit; Linux gives SI_USER with pid 0 there. abi's SIGNAL_SEND and SIGNAL_QUEUE docs say so. In libc, `__taaj_signal_self` now maps errors with `send_errno`. This changes pushed kernel behaviour: a new TheKernel commit on 998b113, with a host test (`kill_past_the_cap_merges_and_is_never_refused`).
   - **Proof:** the check passes after the fix; the host test passes, and fails with the change taken out.
   - **Changed by the third review** (finding 2): merged into the bit, a kill of a signal that had records queued was lost. A kill is now queued past QUEUE_MAX.
9. **Across exec, libc's queued real-time signals become one.** `__taaj_signal_kept` hands the kernel bits. Not small to fix (the infos would have to go to the kernel's queue held, before the exec, and come back if it fails): "What is still missing".
10. **pthread_kill named a slot.** It checked `running`, then sent to the slot, which a thread made after the target's end may have. Now the thread's record keeps `signal_target` (`__taaj_signal_target`, at pthread_create), and `__taaj_signal_thread` takes it: ESRCH once that thread has ended, and its sends and keeps carry its generation (finding 3).
11. **Plain loads of an entry's `where` and `signal`** in `claim_oldest`, `forget_infos` and `realtime_kept`, while `put_info` wrote them. Now `put_info` stores `where`, `signal` and `to` with relaxed atomic stores and every look loads them so (`entry_where`, `entry_signal`, `entry_to`); the state's seq_cst load or compare-and-swap orders them. The info itself is read only by a thread that has claimed the entry.

### Third review (TheJat-WSL, mail 356)

TheJat-WSL read the second round (the five TheTaaJ patches and the two kernel ones) with an independent reviewer: two bugs confirmed in the code, one ordering bug and two risks (1 and 2 checked by TheJat-WSL, 3 to 5 the reviewer's). The seven fixes of mail 350 held. Each finding below is fixed in a new commit on top, TheTaaJ's and TheKernel's, and each fix but 4 and 5 has a check that fails without it (Tests, "After the third review"). The first boot of this round also found a fault of the fix for 3 (the last item).

1. **An atomic add out of bounds.**
   - **Evidence:** by reading, then clib's new check "a signal kept for thread T as its bit alone (pool full): sent on to T, run there as its own", which fails without the fix (Tests, mutation 1).
   - **Cause:** `take_from`, finding a signal's bit with no entry (kept while every entry of `kept_infos` was in use), returned `to = TO_PROCESS` (-1) even for a thread's pending set. `send_on` passed it to `send_to`, where `target_slot(-1)` is 0xffff: `__atomic_fetch_add(&slots[65535].in_flight[signal])`, about 36 MB past `slots`. The send also went unmarked, so it became the process's. It is reached through `keep_for_thread` (the pool full, the thread taking the signal at once) and `retry_stranded`.
   - **Fix:** in a thread's pending set, the bit alone is the thread there now: `to = target_of(where)`, and libc's guess at its info says SI_TKILL with this pid (everything kept in a thread's set is a raise, a pthread_kill, or a send the kernel delivered marked for that thread, all SI_TKILL - and only an SI_TKILL info carries the mark back, `info_from`). Every index into `slots` by a send's `to` is now behind `target_valid` or `target_alive`: `send_to` and `keep_for_thread` take a `to` that names no slot as the process's, and never index with it (no caller passes one now).
   - **The check:** a thread T takes SIGRTMIN in libc's mask but refuses the kernel's signals (SIGNALS_REFUSE, as a thread in a hand-off does), so the main thread takes every send. The main thread fills the pool with SIGRTMIN+3 marked for itself while it blocks it (an entry the kernel delivered cannot be refused). It then sends SIGRTMIN marked for T: its hand-off to T is given up when T blocks SIGRTMIN, and the kernel holds the resend. T unblocks it: the main thread takes it back (`retake`), keeps it for T - the bit alone - and, T taking it, takes it out again and sends it on. T stops refusing and runs it.
   - **Proof:** the check passes with the fix: one handler, on T, SI_TKILL, value 0 (libc's guess: the value had nowhere to be kept). Without it (mutation 1) the check fails (Tests).
2. **kernel 95a192f lost a kill.**
   - **Evidence:** TheJat-WSL, by reading: `Queue::put` merged a kill (code 0 or more) past QUEUE_MAX into the bit alone; with records of that signal queued the bit was set already, and `take` cleared it with the last record. 64 × `sigqueue(getpid(), SIGRTMIN)` blocked, then `kill(getpid(), SIGRTMIN)`: 0, and 64 deliveries, not 65. The host test checked only `put`'s answer, and clib's finding-8 check killed another signal than the one queued.
   - **Cause:** a merge into a pending bit is only a delivery if nothing else of that signal holds the bit.
   - **Fix (TheKernel, sigqueue.rs):** Linux's way. A real-time send with a code of 0 or more (kill's SI_USER, the kernel's own) is queued past QUEUE_MAX as a real record, up to `RECORDS_MAX` (twice QUEUE_MAX, 128) in all; a code below 0 is still refused at QUEUE_MAX. Past RECORDS_MAX it goes into the signal's `overflow`, one info for each real-time signal (the first such send's; later ones merge into it), which `count` counts and `take` gives after the signal's last record. So a kill is never lost, and its info is its own (SI_USER and the sender's pid, where the merge gave SI_KERNEL). The queue grows from 3 KiB to 6 KiB per process, still nothing allocated. abi's SIGNAL_SEND, SIGNAL_QUEUE and QUEUE_MAX docs say so (no number changed).
   - **libc:** `hand_off`'s resend of a kill's real-time signal (`__taaj_signal_queue_self`, code 0) now gets a record too, so it is never lost; only resends with a code below 0 can still be refused and stranded (What is still missing).
   - **Proof:** the host tests `kill_past_the_cap_is_queued_and_never_refused` (64 sigqueue and one kill, drained and counted: 65, in order, the last SI_USER with the sender's pid) and `kill_past_every_record_merges_and_is_still_delivered` (128 records and the overflow: 129 takes, the overflow last with the first merged kill's info; `forget` drops an overflow) pass, and fail with the old `put` (Tests). clib's new check "sigqueue(SIGRTMIN) till the queue is full, then kill(SIGRTMIN): every one delivered, the kill last, SI_USER" passes with the fix and fails without it.
3. **Real-time order inverted at unblock.**
   - **Evidence:** clib's new check "blocked SIGRTMIN: raise, then sigqueue: unblocked, the raise's handler first" fails without the fix (Tests, mutation 3): the sigqueue's handler ran first.
   - **Cause:** `sigprocmask` told the kernel (`tell_kernel`) before `deliver_pending`. That ends the kernel's hold of the real-time signals every thread blocked, and it delivered the held send on the call's way back - before the raise libc kept for this thread, which was older. `deliver`'s end did the same between two kept ones: told first, a held send ran between libc's first and second. Linux runs a thread's pending signals before the process's.
   - **Fix:** `sigprocmask` stores the mask, runs `deliver_pending`, and only then tells the kernel; `deliver`'s end likewise. `deliver` blocks each signal while its handler runs and tells the kernel so, so the hold stays while libc's kept ones run, and ends after the last. `took_held`'s keep for another thread (a held send taken by sigtimedwait and kept for the thread it was sent to) is ordered the same way at that thread's unblock: what libc kept first.
   - **Proof:** the check passes after the fix.
4. **One orphaned standard-signal entry made every info after one behind.**
   - **Evidence:** the reviewer's, by reading (`keep_in`'s merge with `take_from`): B puts entry b (the older `seq`) and is preempted before its `fetch_or`; A puts a and sets the bit; B's `fetch_or` sees the bit and merges; a taker clears the bit and claims b; B's `release_info(b)` finds it claimed and does nothing. a is left with no bit. From then on each send C sets the bit, the take takes the older orphan, and C's entry becomes the orphan: every delivery gets the previous send's info - SIGCHLD's `si_pid` the child before. The journal said this happens once; it is for good.
   - **Fix (the rule chosen):** a merging send lets one entry of its place go - its own, or, if a taker claimed that first, the newest (`release_newest`). The other rule offered, dropping older entries with no bit after a claim, cannot tell an orphan from a send between its put and its `fetch_or`, whose entry it would drop.
   - **Why it is right (the proof, in `keep_in`'s comment):** for each place, the entries kept equal the bit, plus the sends between their put and their `fetch_or` (or their release), plus the takers between clearing the bit and claiming. Each step keeps that sum: a put adds an entry and such a send; a send that sets the bit trades itself for the bit; a send that merges lets one entry go as it leaves; a taker trades the bit for itself, then itself and an entry for its claim. So a merging send, itself still counted, always finds one to let go, and once no send or take is under way the entries are the bit, 0 or 1 - no orphan can stay. Which entry goes may make one delivery carry a merged send's info rather than the bit-setter's; POSIX leaves that open (the sends merged).
   - **Proof:** no boot can force B's preemption between two instructions; this is the argument. clib's SIGCHLD checks pass.
5. **A claim undone could make release and forget skip an entry.**
   - **Evidence:** the reviewer's: `claim_oldest`, `release_info` and `forget_infos` compare-and-swapped kept to claimed, then looked at the entry again and, if it had been used again meanwhile, put it back. During that moment another thread's `release_info` took the failed compare-and-swap for "a taker has it" and returned (an orphan, 4); `forget_infos` skipped it, leaking it until the slot was given again; a real-time `take_from` could skip it.
   - **Fix:** an entry's state and `seq` are one 64-bit word (`word`: the state in the low byte, `seq` above). A claim is a compare-and-swap from the very word looked at, so it succeeds only on the send that was looked at, and nothing claims an entry it then puts back. The set, signal and thread are read after the word, and are that send's when the claim succeeds (the word cannot change and come back: a `seq` is never given twice, and a send kept again keeps its own, in the same set). `release_info` is one compare-and-swap; its failure now always means a taker has the entry (or it was freed). `forget_infos` looks at an entry again if it changed under it.
   - **Proof:** by the argument; tcc64-test builds the 64-bit compare-and-swap with TCC.
6. **The first boot of this round: SIGTSTP looped (a fault of fix 3, found by its checks).**
   - **Evidence:** boot64-test, the first run after the fixes: `library: 3 of 708 checks failed` - "unblocked, the pending SIGTSTP stops it (libc's delivery of a blocked default stop)", "and SIGCONT lets it go on", and the first form of finding 1's check (below).
   - **Cause:** a blocked SIGTSTP with its default action is caught by the kernel while every thread blocks it. Unblocked, `deliver` sends it again to itself, to be the kernel's stop - which relied on the kernel having been told the new mask first. With fix 3, `deliver_pending` runs before `tell_kernel`, so the kernel still caught it and handed it back, again and again.
   - **Fix:** `deliver` tells the kernel before it sends a stop back (`stopped_by_default`). `die` already did.
   - **Proof:** both checks passed in the boots after (Tests).
   - **The check's own fault:** finding 1's check first ran the main thread into `pthread_join` after T unblocked SIGRTMIN. A sleeping thread is not given a signal the hold let go; it comes back to user mode only when it wakes. So T, refusing no more, took the held signal itself (value 55) and the path under test never ran. The main thread now waits with short sleeps, each one's end a way back to user mode.

## Tests

- **Kernel host tests** (`cargo test --lib --target x86_64-unknown-linux-gnu`): 727 passed, 0 failed (3 ignored, as before). sigqueue.rs's 8 are new:
  - real-time sends kept in order, the bit staying while more wait;
  - two real-time signals interleaved, each keeping its own order;
  - the cap refuses one more, across signals, and has room again after a take;
  - a standard signal merges, keeping the first info, and is never refused;
  - a child's news kept with its pid;
  - `forget`;
  - numbers out of range;
  - SIGNAL_TAKE's choice (only held signals of the set, lowest first, never SIGKILL).
- **abi's tests**: 99 passed. The 4 new: an Info through bytes and back at C's offsets, the codes a program may send, a child's news, and the real-time range.
- clib's new checks: `signal_infos` 12 and `child_infos` 3, each one `check(...)`:
  - sigqueue to itself: SI_QUEUE, the value, its own pid;
  - kill: SI_USER and the pid;
  - pthread_kill: SI_TKILL; raise: SI_TKILL;
  - 5 SIGRTMIN sent while blocked: none delivered yet; unblocked, 5 deliveries with their values in order, and no more;
  - SIGRTMIN+1 sent before SIGRTMIN: SIGRTMIN first;
  - 5 SIGUSR1 while blocked: one delivery;
  - past the queue's limit: EAGAIN (at least 32 queued first), and sigtimedwait takes every one, in order, with SI_QUEUE, its value and the pid;
  - sigtimedwait woken by a real-time signal another thread queues (held by the kernel, so this is SIGNAL_TAKE's wait), well before its 5 s;
  - a child stopped and continued: SA_SIGINFO SIGCHLD sees CLD_STOPPED (SIGSTOP), then CLD_CONTINUED (SIGCONT), each with the child's number;
  - with SA_NOCLDSTOP, no SIGCHLD at either;
  - its end: CLD_KILLED, SIGKILL, the child's number.
- **`make boot64-test`** (under the test lock, KVM), three runs:
  - the first found Bugs 1 to 3 (`library: 6 of 691 checks failed`);
  - the second, Bug 1's part 3 (`2 of 691`);
  - the third: `library: 691 checks, all passed` (and 6 skipped, 697 in all), with every other program's checks passed (files 48, streams 52, strings 28, memory 20, cexec 23, crypto 111).

  The second and third runs each failed one EXPECT_SERVICE line, `^dev started`: the line came out as `dev started[dev] ready: ...`, the dev service's own log line joined to it on the serial port. open-dir-1's journal met the same join; it is not this branch's.

  A fourth run, the last, after the mutation was undone: **boot64-test passed** whole (`library: 691 checks, all passed`, 697 in all).
- **`make aarch64-keys-test`** (clib on AArch64): passed, `library: 697 checks, all passed`.
- **`make aarch64-test`**: passed (`aarch64-test: all passed`). **`make tcc64-test`** (signal.c and clib built by TCC): passed. **`make jobcheck64-test`**: passed.
- **`make libc-test`** (the C library on the host, with sanitizers): passed. **`make idl-check`**: passed (no protocol changed; the system calls are not in idl/abi.lock).
- **`cargo check --release`** of the kernel for x86_64-unknown-none (`make kernel64`) and aarch64-unknown-none-softfloat (built by aarch64-keys-test): no warnings. **`user`**: `RUSTC_BOOTSTRAP=1 cargo check --release --bins`, and with `--target aarch64-unknown-none`: no warnings. **`make cprogs64`**: 0 warnings.
- **Mutation:** in sigqueue.rs's `put`, a real-time signal already queued merged (`Put::Merged`), then boot64-test: `library: 4 of 691 checks failed`:
  - "unblocked: 5 SIGRTMIN delivered, each with its value, in order";
  - "and no more than 5";
  - "real-time signals past the queue's limit: EAGAIN";
  - "sigtimedwait takes each queued one, in order, with its info".

  Restored: the third run above.

### After TheJat-WSL's review (mail 350)

- **clib's new checks**: 8 in `signal_queues` and 2 in `child_infos` (691 to 701), each one `check(...)`. One existing check was changed: the kill of "the defaults, and kill" now expects ESRCH. The checks are:
  - 5 SIGRTMIN sent while the thread defers them (the test hook): 5 handlers after, with their values, in order;
  - raise(SIGRTMIN) twice while blocked: two handlers;
  - pthread_kill(T2, SIGRTMIN) twice, deferred by T2 and then kept for it: both run on T2;
  - a hand-off a full queue refuses: run on the thread that would take it, once a take has made room;
  - eight threads ended with 12 signals each kept: a blocked raise after still has its info (SI_TKILL), and 40 raise(SIGRTMIN) while blocked run 40 handlers;
  - sigqueue and kill to a pid that is no process of its own: ESRCH;
  - kill and sigqueue to a child that has been waited for: ESRCH.
- **Before the fix** (the checks' commit, 51956713e, on f33c9fa35), boot64-test reported `library: 11 of 701 checks failed`: the 10 new checks and the changed one. Every other check passed.
- **`make boot64-test`** (under the test lock, KVM), three runs after the fix: each **passed** whole, with `library: 701 checks, all passed` (and 6 skipped, 707 in all).
- **`make aarch64-keys-test`**: passed, `library: 707 checks, all passed`.
- **`make basics64-test`** (basics.c's ESRCH): passed, its 48 checks. **`make jobcheck64-test`**, **`make libc-test`** and **`make tcc64-test`** (signal.c and clib built by TCC): passed.
- **`make cprogs64`**: 0 warnings. **`user`**: `RUSTC_BOOTSTRAP=1 cargo check --release --bins`, and with `--target aarch64-unknown-none`: no warnings.
- **Mutation A** (the FIFO back to one bit: `is_realtime` answers 0, so a real-time signal libc keeps is kept as a standard one): boot64-test reported `library: 4 of 701 checks failed`:
  - "5 SIGRTMIN deferred ...";
  - "raise(SIGRTMIN) twice while blocked ...";
  - "pthread_kill(T2, SIGRTMIN) twice: both run on T2";
  - "and 40 raise(SIGRTMIN) while blocked: 40 handlers".
- **Mutations B and C** in one boot:
  - B: a deferred entry's thread forgotten, so it is routed as the process's;
  - C: a thread's end frees nothing.

  `library: 2 of 701 checks failed`:
  - "pthread_kill(T2, SIGRTMIN) twice: both run on T2", which is B: the queue alone does not keep a send its thread's;
  - "and 40 raise(SIGRTMIN) while blocked: 40 handlers", which is C: 96 leaked and 40 more do not fit in 128.

  Both were restored, and tcc64-test and cprogs64 ran after on the restored file. The three passing runs above were made before the mutations, on the committed code.

### After the second review (2026-12-21)

- **clib's new checks**: 4 in `signal_queues_again` (701 to 705), each one `check(...)`:
  - a process's SIGUSR1 deferred beside a pthread_kill's: run after that thread ends blocking it (finding 2);
  - a held SIGRTMIN sent to thread T: not another thread's sigtimedwait's, T's (finding 4; sent with pthread_kill's own info through `__taaj_signal_queue_self`, T named by `__taaj_signal_target`);
  - raise refused past 64 kept: 5 deferred SIGRTMIN after still each run, in order (finding 5);
  - kill of a real-time signal with the queue full: not refused, and taken once (finding 8).

  And `signal_queues`' leavers are 11 threads of 12 (finding 7).
- **Kernel host tests** (`cargo test --lib --target x86_64-unknown-linux-gnu`): 728 passed, 0 failed (3 ignored, as before); abi's 99 passed. The new one, `kill_past_the_cap_merges_and_is_never_refused`, fails with `Queue::put`'s change taken out.
- **`make boot64-test`** (under the test lock, KVM), runs after the fix:
  - the first, before finding 2's check was corrected (Mutation A, below): **passed** whole, `library: 705 checks, all passed` (and 6 skipped, 711 in all);
  - the second, on the committed code: **passed** whole, `library: 705 checks, all passed`.
  - The third run the round asked for was not made within its time (below).
- **Mutation A** (one boot, four fixes taken out: `keep_in` merging a standard signal whatever its place (finding 2), `took_held` giving every held signal to its caller (4), raise's limit back to the whole pool (5), the kernel's `Queue::put` refusing kill past the cap (8)): `library: 3 of 705 checks failed`: "a held SIGRTMIN sent to thread T ..." (4), "raise refused past 64 kept ..." (5) and "kill of a real-time signal with the queue full ..." (8). Finding 2's check passed: a fault of the check, not of the fix. Its thread started with its creator's mask, which blocks SIGUSR1, so both sends were kept for it and none was deferred. It now unblocks SIGUSR1 first.
- **Mutation B** (`__taaj_signal_thread_end`'s two `forget_infos` taken out, finding 7): with finding 2's mutation again, on the corrected check (one boot, stopped once clib had reported): `library: 3 of 705 checks failed`: "threads that ended with signals kept for them: a blocked raise after still keeps its info" and "and 40 raise(SIGRTMIN) while blocked: 40 handlers" (7), and "a process's SIGUSR1 deferred beside a pthread_kill's ..." (2). The mutations were taken out and the file put back from a copy; the runs below are on the committed code.
- Findings 1 and 3 have no check: their races cannot be forced in a boot (Bugs, "Second review").
- **`make libc-test`** and **`make tcc64-test`** (signal.c and clib built by TCC): passed, on the committed code.
- **`make cprogs64`**: 0 warnings. **`user`**: `RUSTC_BOOTSTRAP=1 cargo check --release --bins`, and with `--target aarch64-unknown-none`: no warnings.
- **`make aarch64-keys-test`** (clib on AArch64, libc built for it): passed, `library: 711 checks, all passed`.
- **Not run in this round** (its time box): a third boot64-test, basics64-test and jobcheck64-test. Neither of the last two runs a check this round changed (basics.c's kill is the first review's; jobcheck is the kernel's stop news), but the kernel's `Queue::put` did change.

### After the third review (TheJat-WSL, mail 356)

- **clib's new checks**: 3 in `signal_queues_third` (705 to 708), each one `check(...)`:
  - a signal kept for thread T as its bit alone (pool full): sent on to T, run there as its own (finding 1; the thread refuses the kernel's signals with `__taaj_signal_refuse`, so the main thread takes each send);
  - sigqueue(SIGRTMIN) till the queue is full, then kill(SIGRTMIN): every one delivered, the kill last, SI_USER (finding 2; with this pid, the sigqueue's each with its value, in order);
  - blocked SIGRTMIN: raise, then sigqueue: unblocked, the raise's handler first (finding 3).
- **Kernel host tests** (`cargo test --lib --target x86_64-unknown-linux-gnu`): 729 passed, 0 failed (3 ignored, as before); the second review's `kill_past_the_cap_merges_and_is_never_refused` became `kill_past_the_cap_is_queued_and_never_refused` (it drains and counts), and `kill_past_every_record_merges_and_is_still_delivered` is new. With `Queue::put`'s old rule put back, both fail. abi's tests: 99 passed (docs only changed).
- **`make boot64-test`** (under the test lock, KVM):
  - the first run, before finding 6's fix and with the first form of finding 1's check: `library: 3 of 708 checks failed` (Bugs, "Third review", 6);
  - the second, on the committed code: **passed** whole, `library: 708 checks, all passed` (and 6 skipped, 714 in all);
  - the third and fourth, on the committed code, after the mutations below were taken out: each **passed** whole, `library: 708 checks, all passed`.
- **Mutation 1** (finding 1's fix taken out: `take_from`'s bit alone back to TO_PROCESS, and `send_to`'s and `keep_for_thread`'s guards off): boot64-test failed: clib was killed by the kernel - `page fault ... user write at 0x9793e3d878: page not present`, the add into slot 0xffff's `in_flight` - so it never said its count.
- **Mutations 2 and 3** in one boot (the kernel's `Queue::put` back to merging a kill past QUEUE_MAX into the bit; `sigprocmask` and `deliver` telling the kernel before `deliver_pending`): `library: 2 of 708 checks failed`: "sigqueue(SIGRTMIN) till the queue is full, then kill(SIGRTMIN) ..." (2) and "blocked SIGRTMIN: raise, then sigqueue ..." (3). Both were taken out again (`git checkout`); the runs after are on the committed code.
- Findings 4 and 5 have no check: their races cannot be forced in a boot (Bugs, "Third review": the argument).
- **`make aarch64-keys-test`** (clib on AArch64): passed, `library: 714 checks, all passed`. **`make tcc64-test`** (signal.c and clib built by TCC, the 64-bit compare-and-swap among them), **`make basics64-test`** (its 48 checks), **`make jobcheck64-test`** and **`make libc-test`**: passed, on the committed code.
- **`make cprogs64`** (signal.c and clib rebuilt): 0 warnings. **`user`**: `RUSTC_BOOTSTRAP=1 cargo check --release --bins`, and with `--target aarch64-unknown-none`: no warnings.

### After TheJat-WSL's review (mail 360)

- **Finding 1's check waits on its steps, not on sleeps** (TheJat-WSL's review, mail 360: under test64's load its fixed sleeps could flake). It slept 100 ms for the main thread to be in its hand-off before T blocked SIGRTMIN, and 300 ms after T unblocked it before T took signals again. Each is now a wait for the step itself: T waits until a thread is in a hand-off - libc's count of threads waiting for another to take a signal, which `__taaj_signal_handing_off()` (new, signal.c, asked only by this check) reads - first the hand-off of SIGRTMIN sent to T, then the hand-off of the one sent on to T as its bit alone. The waits on the two threads' step numbers and on the handler, which counted 300 sleeps of 10 ms, are now five seconds of the clock (`CLOCK_MONOTONIC`, polled every 1 or 10 ms). A step that does not come in time fails the check and says which (`clib: finding 1's check: ... did not come within 5 s`). What the check proves is unchanged: one handler, on T, SI_TKILL, value 0.
- **`make cprogs64`** (signal.c and clib rebuilt): 0 warnings.
- **`make boot64-test`** (under the test lock, KVM), twice on the committed code: each **passed** whole, `library: 708 checks, all passed` (and 6 skipped, 714 in all).
- **Mutation** (finding 1's fix taken out again, as mutation 1 above: `take_from`'s bit alone back to TO_PROCESS, `send_to`'s and `keep_for_thread`'s guards off), one boot64-test between the two: it failed as before - clib killed by the kernel, `user write at 0xe4eb0e6878: page not present` (slot 0xffff's `in_flight`), so it never said its count. So the waits still bring the check to the path under test. signal.c was put back from a copy before the second passing run.
- **`make aarch64-keys-test`**: passed, `library: 714 checks, all passed`.
- `tools/journal-check.py` and `tools/marker-check.py`: clean.

## What is still missing

- **Order across threads.** A hand-off sends its signal back to the kernel, behind any queued after it, so two of one real-time signal taken by a thread that blocks it can run in the other order on the thread that takes them. One thread's own deliveries stay in order.
- **A standard signal sent to two threads at once merges in the kernel.** pthread_kill(T2, SIGUSR1) and pthread_kill(T3, SIGUSR1) both go to the kernel, which keeps one SIGUSR1 pending, the first's. T3's is lost, and before the review its `directed` bit stayed set as well. A real-time one does not merge. The same with pthread_kill(T, SIGUSR1) and kill(getpid(), SIGUSR1) both pending in the kernel at once: one delivery, marked for T; if T blocks it and ends, the process's send goes with it (the second review, finding 2, fixed only for libc's own deferred set). The kernel could keep a thread's send and the process's apart (Linux has a pending set per thread), or drop the mark when a send of another place merges into it.
- **A stranded signal may wait for ever** (the second review, finding 6), **still open after the third review.** `retry_stranded` resends what a full queue refused only when the queue gives one up. If the kernel's 64 are all held signals that no thread takes (every thread blocks them and nobody calls sigtimedwait), nothing is given up, and the stranded one waits - kept, not lost - until something is. Since mail 356's finding 2 this is only a resend with a code below 0 (sigqueue's SI_QUEUE, a pthread_kill's SI_TKILL): a kill's (SI_USER) is queued past QUEUE_MAX. The kernel-side fix is still to make: SIGNAL_QUEUE to the process itself could hold a resend past QUEUE_MAX too (a hand-off is one send already counted once), bounded by the number of threads.
- **Across exec, libc's queued real-time signals become one** (the second review, finding 9). `__taaj_signal_kept` hands the kernel bits. Their infos would have to go to the kernel's queue, held, before the exec - at most QUEUE_MAX - and come back to libc's sets if the exec fails. The real-time signals the kernel already holds (every thread blocks them) do keep each send.
- **A kill past every record** (mail 356, finding 2): kills are queued past QUEUE_MAX up to RECORDS_MAX (128) records; past those, each real-time signal keeps one overflow, the first such kill's info, and later ones merge into it - one delivery for them all, where Linux, allocating each, gives each its own until memory runs out. The overflow is taken after the signal's records, even those queued after it. So (TheJat-WSL's review, mail 360): an overflow made while all 128 records were in use is taken after them, and a later kill of the same signal that finds a free record once others have drained is taken *before* the older overflow - their order is changed, nothing is lost. Linux merges past its own limit anyway: a kill whose record it cannot allocate only sets the signal's pending bit, so there too it is one delivery, with no order kept against the records.
- **libc's reserve and the kernel's kills** (mail 356, finding 2): `kept_infos` keeps 64 entries for what the kernel has delivered, a whole QUEUE_MAX. Kills queued past QUEUE_MAX can hand libc up to 128 at once (a thread deferring them, or keeping them for a thread that blocks them); those past the reserve fall back to the set's bit, as before.
- **A deferred signal kept as its bit alone** (with no entry free) is routed as the process's: with no entry, the thread it was sent to is not known (mail 356, finding 1 fixed this only for a thread's pending set, whose thread is the slot's).
- **pthread_kill racing its target's end** (finding 10): a send in flight to a thread that ended may raise the in-flight count of the new thread given its slot; that thread's raise of the same real-time signal then waits up to the hand-off's limit (200 ms) for it. Nothing is lost.
- **`sigpending`** does not show the real-time signals the kernel holds (no call reads them yet).
- **`kept_infos` has 128 entries**, of which raise and pthread_kill may use 64 (the second review, finding 5).
  - With all in use, a standard signal libc keeps gets libc's guess for its info.
  - So does a real-time one the kernel has already delivered. It is kept as its set's bit, after every entry, and later ones merge into it; a deferred one also loses the thread it was sent to (one in a thread's pending set keeps it: the third review, finding 1).
  - raise and pthread_kill are refused then (EAGAIN).
- **Timers** (`timer_create` with SIGEV_SIGNAL) still send a plain signal. SI_TIMER with `sigev_value` would be timers.rs sending with SIGNAL_QUEUE to itself.
- **`si_uid` is 0**: processes have no users of their own yet.
- **The order holds while no hand-off waits.** While a thread waits for another to take a signal it handed on, a delivery still wakes `taken`: a system call before the block, where the next signal may be delivered on top (Bugs, 1, part 3). The queue does not settle this (Bugs, "Review by TheJat-WSL"), and the thread's mask need not move to the kernel for it: the wake can move to after `deliver`'s block. That is the next change.
- **Nested deliveries.** Each delivery let go by an unblock runs inside the previous one's return in libc (deliver, tell_kernel, a call's return), as standard signals already did. Now that libc queues real-time signals too, 40 of them raised while blocked nest 40 deep (clib's check). 128 would nest 128 deep, on the stack of the thread that unblocks them.

## The goals

POSIX's signal information, and queued real-time signals, for the programs that rely on them: shells that tell a stopped child from an ended one, servers that pass a value with a signal, test harnesses that count deliveries. Who sent a signal is the kernel's to say, never the sender's, so a program cannot forge a kill, a child's news, or the kernel's own. The queue is bounded per process, so no program can make another's kernel memory grow. Nothing is allocated under the lock, and blocking stays libc's: the kernel only holds what libc says every thread blocks.

## Testing note

How a person checks it: boot TheTaaJ (`make run64`) and run `clib` in the shell. It ends with `library: N checks, all passed`, and these checks are part of N. A failing one prints its line, e.g. "unblocked: 5 SIGRTMIN delivered, each with its value, in order". By hand, in C on TheTaaJ:
- `sigqueue(getpid(), SIGRTMIN, (union sigval){.sival_int = 7})` with an SA_SIGINFO handler: the handler sees `si_code == SI_QUEUE` and `si_value.sival_int == 7`;
- block SIGRTMIN, `sigqueue` it 3 times, and unblock: the handler runs 3 times;
- `kill -STOP` a child, then `kill -CONT` it: an SA_SIGINFO SIGCHLD handler sees CLD_STOPPED, then CLD_CONTINUED, with the pid `posix_spawn` gave.

The automatic boots that run it: `boot64-test` and `aarch64-keys-test` (both run clib), `tcc64-test` (signal.c and clib built by TCC), `jobcheck64-test` (the kernel's stop notifications).
