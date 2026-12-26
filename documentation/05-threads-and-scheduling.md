# 05. Threads and scheduling

This chapter is about how TheTaaJ shares its CPUs between many pieces of running code. It starts with the smallest idea, a thread, and with the switch from one thread to another. Then it adds the timer that takes the CPU away from a thread that does not give it up, the queues that threads wait in, and the rules that make all of it safe when several CPUs run at once. After that come the features a real system needs: threads inside user programs, CPU time, priorities, fine timers, futexes, fair shares and budgets, priority lending, and the benchmark that measures it all.

Read [Overview](01-overview.md) first. The CPU's registers, interrupts, the APIC timer and the interrupts between CPUs are explained in [The x86_64 CPU](03-x86_64-cpu.md); this chapter uses them. Kernel stacks and page tables are in [Memory](04-memory.md). Programs, system calls and the way into user mode are in [Processes and system calls](06-processes-and-system-calls.md). Channels and calls between processes, which priority lending works on, are in [IPC and capabilities](07-ipc-and-capabilities.md). The C library's pthreads are in [The C library](12-the-c-library.md), and the AArch64 side of the context switch is in [AArch64 and portability](17-aarch64-and-portability.md). How the tests are run is in [Testing and workflow](19-testing-and-workflow.md).

All kernel paths below are in the TheKernel submodule, under `kernel/kernel64/src/`, unless they start with `kernel/abi/`, `user/` or `libc/`. The scheduler is split in two, and that split runs through the whole chapter:

- `sched.rs` is the **policy**: who runs next. It has no assembly and no hardware in it, so it is tested on the development machine ("the host") with `cargo test`. It has 62 tests today.
- `threads.rs` and `arch/x86_64/context.rs` are the **mechanism**: stacks, registers, the switch itself, the timer.

---

## 1. Threads and the context switch

### The idea

A CPU runs one stream of instructions at a time. A **thread** is one such stream that the kernel can stop and start again: its registers, its stack, and where it is in its code. When a thread is stopped, its registers are saved in memory. When it is started again, they are loaded back, and the thread continues as if nothing happened. Saving one thread and loading another is a **context switch**.

There are two kinds of switch:

- **Cooperative**: the thread itself calls a function (`yield`, `sleep`, a wait) that gives the CPU away.
- **Preemptive**: an interrupt arrives, and the kernel decides to take the CPU away. That is section 2.

A switch inside the kernel can be very small. The compiler's calling convention already says which registers a called function may destroy (**caller-saved**: RAX, RCX, RDX, RSI, RDI, R8-R11) and which it must give back unchanged (**callee-saved**: RBX, RBP, R12-R15, and RSP). The switch is written as a function. Whoever calls it has already saved the caller-saved registers it cares about. So the switch only needs to save the six callee-saved registers and the stack pointer.

A thread also has a **state**. The kernel needs to know if it is running now, ready to run, sleeping until a time, blocked until someone wakes it, or finished.

### An analogy

Think of one desk and many workers. Only one worker can sit at the desk. When a worker gets up, they put a bookmark in their book and leave their notes in a drawer with their name on it. The next worker opens their own drawer and picks up where their bookmark is.

The analogy stops being accurate in one way. A real worker remembers what they were doing. A thread remembers nothing by itself: everything it "knows" is in the saved registers and its stack. If the drawer is mixed up with another one, the thread does not notice. It just continues someone else's work. That is why section 4 has rules about drawers.

### How TheTaaJ does it

The states are an enum in the policy:

`kernel/kernel64/src/sched.rs:115-126`
```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Running,
    Ready,
    /// Until the given tick.
    Sleeping(u64),
    /// Until someone calls `wake`.
    Blocked,
    /// Finished; its resources are freed once it is off the CPU.
    Exited,
}
```

Rust notes:

- `enum State` is a type with a fixed list of values. Unlike a C enum, a value can carry data: `Sleeping(u64)` holds the tick at which the sleep ends.
- `#[derive(...)]` asks the compiler to write some standard code for the type. `Clone, Copy` let a `State` be copied like an integer. `PartialEq, Eq` allow `==`. `Debug` allows printing it with `{:?}`.
- `///` lines are documentation comments. They are attached to the item below them.

The switch itself is assembly. The comment says what the two arguments are: a place to save the old stack pointer (RDI) and the new stack pointer to load (RSI).

`kernel/kernel64/src/arch/x86_64/context.rs:184-251` (trimmed)
```rust
global_asm!(
    ".global switch_context",
    "switch_context:", // (save: *mut u64 = rdi, load: u64 = rsi)
    "    push rbp",
    "    push rbx",
    "    push r12",
    "    push r13",
    "    push r14",
    "    push r15",
    // ...
    "2:  mov [rdi], rsp",
    "    mov rsp, rsi",
    // ...
    "    pop r15",
    "    pop r14",
    "    pop r13",
    "    pop r12",
    "    pop rbx",
    "    pop rbp",
    "    ret",
    "",
    // Where a new thread's first `ret` lands. RBP = 0 ends the chain of
    // frames for anything walking the stack; the ABI wants RSP 16-byte
    // aligned at a call.
    ".global thread_trampoline",
    "thread_trampoline:",
    "    xor ebp, ebp",
    "    and rsp, -16",
    "    call {entry}",
    "    ud2", // thread_entry never returns
```

Read it from top to bottom:

1. Six `push` instructions put the callee-saved registers on the **old** thread's stack.
2. `mov [rdi], rsp` writes the old stack pointer into the old thread's record. Now everything about the old thread is in memory.
3. `mov rsp, rsi` loads the new thread's stack pointer. From this instruction on, the CPU is on the **new** thread's stack.
4. Six `pop` instructions take the new thread's registers off its stack, in the reverse order.
5. `ret` takes a return address off the new stack and jumps there. That is the place where the new thread once called `switch_context` itself. So, for the new thread, the call simply returns.

The `// ...` parts save and load the floating-point and vector registers (with `xsave` or `fxsave`) into a block below the stack pointer. Chapter 03 explains why a kernel must save those for user programs.

**Proved at every boot (hardfloat-1).** Every user program is hard float since hardfloat-1, so these registers hold its numbers across every interrupt. `[selftest] fpu` (`selftest/fpu.rs`) checks the save on the machine, not by reading this code:
- A thread made after another has filled every register must find the reset state.
- Two threads pinned to one CPU, never yielding, each with its own values in every vector register and its own rounding mode, check them all whenever the other has run in between, at least 8 times each.

Two kernels built without the save each failed one of the two checks on every boot (hardfloat-1's journal entry).

A brand-new thread has never called `switch_context`. So the kernel fakes a stack for it that looks as if it had: six zero "registers" and a return address that points to `thread_trampoline`. The first `ret` lands there. The trampoline clears RBP (so a debugger walking the stack stops here), aligns the stack, and calls `thread_entry`, which runs the thread's code. `ud2` is an instruction that always faults; it is there because `thread_entry` never returns.

`global_asm!` is a Rust macro that puts assembly into the program as it is, outside any function. `{entry}` is replaced by the address of a Rust function given further down in the macro.

The Rust side that calls the switch is `threads::schedule_as`. It asks the policy for the next thread, then calls `context::switch(save, load)`. Section 4 shows its most important lines.

Each thread has its own **kernel stack**. In entry 007 they were 64 KiB slots, placed one after the other from `0xFFFF_D800_0000_0000`, each with an unmapped **guard page** below it. A thread that overflows its stack touches the guard page and faults, instead of silently writing over its neighbour's stack.

When a thread ends, its stack cannot be freed by the thread itself: it is still standing on it. So in 007 an exited thread is **reaped** by the next thread to run on that CPU (`threads::reap`, `threads.rs:1051-1086`).

### Why this way

From entry 007's design decisions:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the policy lives | A plain Rust module (`sched.rs`) with no hardware in it, tested on the host | Policy mixed with the switch code: it could then only be tested by booting |
| What the switch saves | Only the callee-saved registers and RSP | Saving all registers in the switch: the calling convention already makes the caller save the rest, so it would be wasted work |
| How a new thread starts | A faked stack whose `ret` lands in a trampoline | A separate "first start" path: two ways to start a thread, one of them rarely used |
| Who frees an exited thread | The next thread to run on that CPU | The thread itself: it is still on its own stack |
| Stack overflow | A guard page below each stack | No guard: an overflow would silently corrupt another thread's stack |

### See it work

The boot self-tests print the thread tests on the serial log. Any boot does; the simplest is `make run64` (QEMU, on the development machine), or the headless `make boot64-test`, whose log is `build/serial64.log`. The lines are printed at lines 356, 379 and 435 of `kernel/kernel64/src/selftest.rs`:

```
[selftest] threads: two yielding threads ran as "ababab"
[selftest] threads: a thread that never yields was preempted
[selftest] threads: sleep(5) took 5 ticks; 200 threads spawned and reaped, nothing leaked
```

The exact order of `a` and `b` in the first line can differ from boot to boot. The test only asserts that it is not `aaabbb` or `bbbaaa`, which would mean `yield` did not hand over the CPU. The "sleep(5) took 5 ticks" and "200 threads" numbers are the ones entry 007 recorded.

The policy is tested on the host, with no boot:

```
cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu sched
```

This runs, among others, `round_robin_in_order_and_idle_never_queued` (`sched.rs:1775-1784`). It takes a few seconds once the crate is built. `make kernel64-test` runs all the kernel's host tests.

### Read more

- [007 Threads: Context Switch, Preemptive Round-Robin, Wait Queues](../docs/journal/007-threads.md)

---

## 2. Preemption, the tick and round-robin

### The idea

Cooperation is not enough. A thread with a bug, or a long computation, may never call `yield`. Then nothing else would ever run. So the kernel uses a **timer interrupt**: a hardware timer interrupts the CPU at a fixed rate, and the kernel takes that moment to decide whether another thread should run. Taking the CPU away from a thread that did not ask is **preemption**. Each timer interrupt is a **tick**.

The simplest fair policy is **round-robin**. Ready threads wait in a line (a queue). The thread at the front runs for a **time slice**, a fixed number of ticks. When its slice is used up and someone else is waiting, it goes to the back of the line.

One more thread is special: the **idle thread**. When no thread is ready, the CPU still has to run something. The idle thread runs `hlt` in a loop, which stops the CPU until the next interrupt. It is never put in the queue; it is what the CPU runs when the queue is empty.

### An analogy

A queue at a shop counter where each customer may be served for two minutes. When the two minutes are up, the customer goes to the back of the queue, but only if somebody else is waiting. If nobody is waiting, they just carry on. The idle thread is the shop assistant reading a newspaper when nobody is there.

It stops being accurate here: a real customer notices the timer. A thread does not. Its registers are saved in the middle of whatever it was doing, and it continues later from exactly that instruction.

### How TheTaaJ does it

The tick runs 100 times a second, so one tick is 10 ms. The slice is two ticks:

`kernel/kernel64/src/sched.rs:127-134`
```rust
/// How many ticks a thread may run before others get a turn.
pub const SLICE: u64 = 2;
/// The same in nanoseconds (100 ticks a second, abi::TICKS_PER_SECOND):
/// a fair thread's slice of virtual time at nice 0 (K99).
const SLICE_NS: u64 = SLICE * 10_000_000;
/// The same, in the unit of virtual time: microseconds of a nice-0
/// thread's running.
const SLICE_V: u64 = SLICE_NS / 1000;
```

`SLICE_V` is used by the fair class in section 12. For now: a thread may run 20 ms, then others get a turn.

At each timer interrupt, `threads::on_tick` runs. It counts the CPU time of the running thread (section 8), asks the policy to count the tick, and wakes sleepers whose time came:

`kernel/kernel64/src/threads.rs:1107-1119`
```rust
pub fn on_tick() {
    if let Some(policy) = try_policy() {
        let cpu = arch::cpu();
        count_if_busy(policy);
        charge(cpu, crate::clock::monotonic());
        policy.tick(now_ns(), cpu);
        sync_release_at_tick(policy, cpu);
        // Sleepers whose time came: this CPU keeps the time for all,
        // but need not run them all.
        tell_idle_cpus(policy, cpu);
        arm_for_sleepers(policy);
    }
}
```

Rust notes: `if let Some(policy) = try_policy()` runs the block only if `try_policy()` returned a value (it returns `None` early in the boot, before the scheduler exists). This is Rust's way of handling "maybe nothing" without null pointers.

The policy does not switch threads by itself. If the slice is used up and somebody is waiting, it sets a flag for this CPU: "choose again". The actual switch happens at the **end** of the interrupt, after the interrupt controller has been told the interrupt is done (the EOI, see chapter 03). Every interrupt ends in `interrupt_done`, which calls this:

`kernel/kernel64/src/threads.rs:1653-1660`
```rust
pub fn preempt_if_needed() {
    let were_enabled = arch::disable_interrupts();
    let due = try_policy().is_some_and(|policy| policy.take_reschedule(arch::cpu()));
    arch::restore_interrupts(were_enabled);
    if due {
        schedule();
    }
}
```

`take_reschedule` reads the flag and clears it in one step. If it was set, `schedule()` switches. Why at the end, after the EOI? If the switch happened before the EOI, the interrupt controller would still think this interrupt was being handled, and would not deliver the next tick until the old thread ran again, perhaps much later.

The host test shows round-robin in order and the idle thread never queued:

`kernel/kernel64/src/sched.rs:2296-2305`
```rust
    #[test]
    fn round_robin_in_order_and_idle_never_queued() {
        let s = Scheduler::new(IDLE);
        for id in 1..=3 {
            s.add(id, 0);
        }
        assert!(s.take_reschedule(0), "new work while idle asks for a switch");
        let order: Vec<_> = (0..7).map(|_| next(&s)).collect();
        assert_eq!(order, vec![1, 2, 3, 1, 2, 3, 1]);
    }
```

Three threads, 1, 2 and 3, take turns. Another test, `a_slice_runs_out_only_when_someone_is_waiting` (`sched.rs:1786-1803`), checks the "only if somebody else is waiting" part.

`#[test]` marks a function that `cargo test` runs. `vec![...]` builds a growable list (a `Vec`). `assert_eq!` stops the test with an error if the two values differ.

### Why this way

From entry 007:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Policy | Round-robin, a slice of 2 ticks (20 ms) | Priorities from the start: nothing needed them yet (they came in entry 124, section 9) |
| Tick rate | 100 Hz | A faster tick: more interrupts for little gain; fine-grained sleeping came later with one-shot timers (section 10) |
| When to switch | At the end of the timer interrupt, after the EOI | Inside the handler, before the EOI: the next tick would wait for the old thread to run again |
| The idle thread | Never queued; run only when the queue is empty | An ordinary queued thread: it would take turns with real work |

### See it work

The self-test line `[selftest] threads: a thread that never yields was preempted` (`kernel/kernel64/src/selftest.rs:379`) is in every boot log. The thread in that test spins without ever calling `yield`, and the test passes only because the tick took the CPU away.

### Read more

- [007 Threads: Context Switch, Preemptive Round-Robin, Wait Queues](../docs/journal/007-threads.md)

---

## 3. Waiting: wait queues and the lost wake-up

### The idea

Most of the time a thread is not computing. It is waiting: for a key press, for a message, for a disk block, for a time. A waiting thread must not use the CPU. So it is taken out of the run queue and put in a **wait queue** that belongs to the thing it waits for. When that thing happens, the code that made it happen **wakes** the waiters: puts them back in the run queue.

The classic bug here is the **lost wake-up**. A thread does this:

1. Check: is there a message? No.
2. Go to sleep.

If the message arrives between step 1 and step 2, the sender looks for sleepers, finds none (the thread is not asleep yet), and does nothing. Then the thread goes to sleep, and nobody will ever wake it. The check and the going to sleep must be one step, as far as any waker can see.

### An analogy

You are waiting for a parcel. You look out of the window: no van. You go to bed. The van came in the minute between, the driver rang, nobody answered, and the driver left. The fix: first put a note on the door, "ring loudly, I am in bed", and only then look out of the window one last time. If the van comes after you looked, the driver sees the note.

Where it stops being accurate: in the kernel, the "note" and the "ring" are the same data. A wake-up that comes after the note does not have to ring a bell; it changes the thread's state back to runnable, and the thread simply does not go to sleep.

### How TheTaaJ does it

A wait queue is a list of **wakers**. A waker is a small shared handle on a thread's scheduling record (entry 249). Waiting is done through `wait_any_until_ns`, which can wait on several queues at once, with an optional deadline. Its comments name the order exactly:

`kernel/kernel64/src/threads.rs:1398-1439` (trimmed)
```rust
pub fn wait_any_until_ns(queues: &[&WaitQueue], deadline: Option<u64>, mut condition: impl FnMut() -> bool) -> Waited {
    loop {
        // Interrupts off from here to the switch: this thread must not
        // be taken off its CPU by the timer while it is marked as
        // waiting, or it would not be put back.
        let were_enabled = arch::disable_interrupts();

        // Rule 2, in three steps. Where wakers will look for me:
        let me = current();
        let waker = current_waker();
        for queue in queues {
            queue.add(&waker);
        }
        // "I am waiting" - so that a wake-up from now on has an effect:
        announce(deadline.map_or(State::Blocked, State::Sleeping));
        // And only now, look. Whatever happens after this look comes
        // with a wake-up that finds the two steps above already done.
        let ended = if !condition() {
            Some(Waited::Done)
        } else if interrupted() {
            Some(Waited::Interrupted)
        } else if deadline.is_some_and(|deadline| now_ns() >= deadline) {
            Some(Waited::TimedOut)
        } else {
            None
        };

        match ended {
            Some(_) => stay(),
            // If a wake-up came since the look, this returns at once:
            // the thread is no longer marked, and keeps its CPU.
            None => schedule(),
        }
        for queue in queues {
            queue.remove(me);
        }
        arch::restore_interrupts(were_enabled);
        if let Some(how) = ended {
            return how;
        }
    }
}
```

The three steps are the note on the door:

1. Add this thread's waker to every queue.
2. `announce`: mark this thread as Blocked (or Sleeping, with a deadline).
3. Only now call `condition()`. It returns `true` while the thread should keep waiting.

If the condition already changed, the thread calls `stay()` (undoes the mark) and returns. If not, it calls `schedule()`, which switches away. If a wake-up came between step 3 and `schedule()`, it has already set the thread back to runnable, so `schedule()` finds nothing to do and returns at once.

There are three ways out, the `Waited` enum: `Done` (the condition changed), `Interrupted` (the process is being killed; chapter 06), `TimedOut`.

Rust notes:

- `queues: &[&WaitQueue]` is a **slice** (a borrowed list) of borrowed wait queues. The function does not own them; it only uses them during the call.
- `condition: impl FnMut() -> bool` is a **closure**: a small function, passed as an argument, that may read and change variables around it. `FnMut` means it may change them; `impl` means "some concrete type the compiler knows, I do not name it".
- `deadline.map_or(State::Blocked, State::Sleeping)` turns an `Option<u64>` into a `State`: `Blocked` if there is no deadline, `Sleeping(deadline)` if there is.

The common simple case has a shorter name. Its `#[must_use]` attribute makes the compiler warn if the caller ignores the result:

`kernel/kernel64/src/threads.rs:1703-1706`
```rust
    #[must_use = "a wait can be cut short: check before relying on the condition"]
    pub fn wait_while(&self, condition: impl FnMut() -> bool) -> bool {
        wait_any(&[self], condition)
    }
```

Waking is `wake_all`. Notice that it does **not** empty the queue. Each waiter removes itself when it leaves (the `queue.remove(me)` above). Section 4 explains why that matters.

`kernel/kernel64/src/threads.rs:1745-1756`
```rust
    pub fn wake_all(&self) {
        let waiters = self.waiters.lock();
        if waiters.is_empty() {
            return;
        }
        with(|policy, cpu| {
            for waker in waiters.iter() {
                policy.wake_by(waker, cpu);
            }
        });
    }
```

`self.waiters.lock()` takes a spin lock and returns a **guard**. The guard unlocks when it goes out of scope, at the end of the function. In Rust you do not call `unlock` by hand: dropping the guard does it.

**Wakers (entry 249).** At first a waker was a thread number, and waking looked the number up in a global directory of threads, under a lock. Entry 249 made a waker an `Arc<Rec>`: a reference-counted pointer straight to the thread's scheduling record. `wake_by` needs no directory. The sleepers waiting for a time are kept, per CPU, in a sorted map `BTreeMap<(time, id), Arc<Rec>>`, so the earliest is always first. One subtle case is a waker that outlives its thread: it must do nothing. The host test `a_waker_outliving_its_thread_wakes_nothing` checks that.

`Arc` means "atomically reference-counted": several owners share one value, and it is freed when the last owner drops it. It is safe to share between CPUs.

### Why this way

From entries 007, 046 and 249:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How to avoid the lost wake-up | Mark yourself waiting, then look (entry 046) | A condition variable with a lock held across the sleep: it needs a lock every waker and waiter share; the mark makes the policy's own lock enough |
| Who takes a waiter out of a queue | The waiter itself, as it leaves | The waker, by emptying the queue: it lost a wake-up and hung one boot in three (entry 046) |
| Waking several queues | `wait_any`, one waker in each | A separate thread per queue, or polling |
| What a waker is | `Arc<Rec>`, straight to the record (entry 249) | A thread number looked up in a directory under a lock: every wake took the directory lock |
| Sleepers by time | A sorted map per CPU, keyed by (time, id) | A list scanned at every tick |

### See it work

Host tests (entry 249): `wakes_by_waker_and_by_the_clock_need_no_directory` and `a_waker_outliving_its_thread_wakes_nothing`, in the `sched` tests above. Entry 249 counted 265 kernel host tests after it; the number has grown since.

The boot self-test `[selftest] smp: threads ran on all 4 CPUs at once; 40000 hand-offs between two threads, none lost; nothing leaked` (`kernel/kernel64/src/selftest/system.rs:93`; the CPU count is the boot's) passes two threads back and forth through wait queues 40000 times. A lost wake-up would hang it.

### Read more

- [007 Threads: Context Switch, Preemptive Round-Robin, Wait Queues](../docs/journal/007-threads.md)
- [046 Threads on Every CPU](../docs/journal/046-threads-on-every-cpu.md)
- [249 Wake-ups without the directory lock](../docs/journal/249-k194-wake-lockless.md)

---

## 4. Many CPUs: the four rules

### The idea

With one CPU, turning interrupts off is enough to make the scheduler's work atomic: nothing else can run. With several CPUs (**SMP**, symmetric multiprocessing), turning interrupts off on one CPU does not stop the others. Two CPUs can look at the same queue at the same instant. Now the scheduler needs **locks**, and it needs rules about the moments when a thread is "between" CPUs.

The dangerous moment is the switch itself. A thread that gives up its CPU is put back in a queue. If another CPU takes it from the queue **before** the first CPU has finished saving its registers, two CPUs run on one stack. That crashes in strange ways, and rarely.

### An analogy

Two desks now, and one shared pile of folders. A worker who gets up puts their folder back on the pile. If the other desk takes it before the first worker has finished writing the last note into it, the second worker continues from a half-written note.

The analogy stops being accurate in speed and scale: the window is a few hundred nanoseconds, and the result is not a confused worker but two CPUs writing to one stack at once.

### How TheTaaJ does it

The rules are written at the top of `threads.rs`. Today they read:

`kernel/kernel64/src/threads.rs:20-46` (trimmed)
```rust
//! 1. **A thread is loaded only after it has been saved.** A thread
//!    that gives way is queued by `pick_next` at once, before its CPU
//!    has saved its registers; another CPU may take it in that moment.
//!    So each thread has a `leaving` flag: set before `pick_next` may
//!    queue it, cleared by its CPU once the switch away from it is done
//!    (`switched`); a CPU that is to load a thread first waits while the
//!    flag is set. Without the wait, two CPUs would be on one stack.
//!    (Until K193 one lock was held across every switch instead - rule
//!    1 was "the lock is held across the switch" - and every switch on
//!    every CPU waited for it.)
//!
//! 2. **Say you will sleep, then look.** A thread that waits first
//!    marks itself blocked and only then checks what it is waiting for.
//! // ...
//! 3. **A waiter stays in its queue until it leaves.** Waking does not
//!    take anyone out (see `WaitQueue::wake_all` for the wake-up this
//!    lost when it did).
//!
//! 4. **A thread is gone when no CPU is on it.** An exited thread's
//!    stack is freed, and `join` returns, only after its CPU has
//!    switched away: the policy has forgotten it (`remove`) and its
//!    `leaving` flag is clear.
```

**Rule 1** has had two forms. In entry 046, one scheduler lock was held across the whole switch: taken before choosing, and released by the **new** thread right after the switch. Rust's lock guards unlock when dropped, and a guard cannot be dropped by "the other thread". So 046 used `mem::forget` to throw the guard away without unlocking, and `force_unlock` on the other side. In entry 153 (section 5) every CPU got its own lock, and holding one across a switch no longer made sense. Instead each thread has a `leaving` flag. Here is the part of `schedule_as` that sets it and waits on it:

`kernel/kernel64/src/threads.rs:903-960` (trimmed)
```rust
fn schedule_as(yielding: bool) {
    let were_enabled = arch::disable_interrupts();
    let cpu = arch::cpu();
    // ...
    // Count the leaving thread's time before the policy names the next.
    charge(cpu, crate::clock::monotonic());
    // Rule 1: marked before `pick_next` may queue it - from that moment
    // another CPU may take it, and must wait until it is saved.
    let leaving = here();
    // ...
    unsafe { (*leaving).leaving.store(true, Ordering::SeqCst) };
    let choose = |policy: &Scheduler| if yielding { policy.pick_next_yielding(cpu) } else { policy.pick_next_with_handles(cpu) };
    let mut decision = choose(policy);
    // ...
    match decision {
        // SAFETY: as above; it stays, so it is still this CPU's.
        None => unsafe { (*leaving).leaving.store(false, Ordering::Release) },
        Some((Switch { .. }, from, to)) => {
            // ...
            let next = at(to);
            // Rule 1: its last CPU may still be saving it. That CPU holds
            while unsafe { (*next).leaving.load(Ordering::Acquire) } {
            // ...
```

After the switch, the CPU's new thread calls `switched()`, which clears the old thread's flag. Any CPU that wants to load that old thread spins in the `while` until then.

Rust notes:

- `unsafe { ... }` marks code the compiler cannot check, here dereferencing a raw pointer (`*leaving`). Each `unsafe` block in TheTaaJ has a `// SAFETY:` comment saying why it is correct. Those comments were trimmed here.
- `Ordering::SeqCst`, `Release`, `Acquire` are **memory orderings** for atomic operations. They tell the CPU and compiler which other memory writes must be visible before or after this one. `Release` on the store that clears the flag, and `Acquire` on the load that sees it cleared, guarantee that the other CPU also sees the saved registers.

**Rule 2** is the wait of section 3. Its other half is in the policy: a thread that was woken before it even left its CPU just stays there:

`kernel/kernel64/src/sched.rs:1642-1666` (trimmed)
```rust
    fn make_runnable(&self, rec: &Arc<Rec>, settings: &Settings, cpu: usize, sync: bool) {
        // ...
        loop {
            let on = rec.rq.load(SeqCst);
            if on == NOWHERE {
                rec.set_kind(RUNNABLE);
                self.place(rec, settings.priority);
                // ...
                self.enqueue(rec, settings, cpu);
                return;
            }
            // Still on CPU `on` (a waiting thread is never queued): if it
            // still is under that CPU's lock, it stays. Its `pick_next`
            // then finds it runnable, with no reason to leave.
            let _guard = self.cpus[on].local.lock();
            if rec.rq.load(SeqCst) == on {
                rec.set_kind(RUNNABLE);
                return;
            }
        }
    }
```

`rec.rq` says which CPU the thread is on, or `NOWHERE`. If it is nowhere, it is put in a queue. If it is still on a CPU, it is simply marked runnable.

**Rule 3** comes from a real bug. In entry 046, `wake_all` emptied the queue as it woke. A thread that waited on two queues, woken by one, was then missing from the other, while it was still between "woken" and "left". One boot in three hung. Now only the waiter removes itself (section 3).

**Rule 4**: `join` (wait for a thread to end) returns only after the thread has been reaped. Entry 153 added a second check, `removable`, after a bug in which `join` returned before the stack was back.

Two of the rules are checked at run time by functions named `rule_1_holds` and `rule_3_holds` (`threads.rs:1323-1345`).

Entry 046 also decided:

- **The boot CPU keeps the time.** Only CPU 0 counts ticks and wakes sleepers at first. (Since entry 128, any CPU's timer interrupt wakes sleepers that are due.)
- **No TLB shootdown then.** When one CPU changes a page table, other CPUs may still have the old mapping in their TLB (a cache of translations). Removing it everywhere is a **shootdown**. Entry 046 did not need one: kernel stacks are never unmapped. Today `tlb.rs` does shoot down, because a process can now have several threads on several CPUs (section 7).
- **An NMI stops the others.** On a panic, the CPU that panics sends a non-maskable interrupt so the other CPUs stop too.

### Why this way

From entry 046 (rows marked "153" are from entry 153, which replaced them):

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Queues | One shared queue (until entry 129) | One queue per CPU from the start: more to get right at once; it came later |
| Rule 1 (046) | Hold the scheduler lock across the switch | Linux's `on_cpu` flag: more state; the lock was simpler for one queue |
| Rule 1 (153) | A `leaving` flag per thread | Holding a lock across the switch: with a lock per CPU, every switch would wait for others' locks |
| Lost wake-up | Mark, then check | A condition variable: needs a shared lock between waker and waiter |
| Time | The boot CPU keeps it | Every CPU counting: needs agreement between CPUs |
| TLB | No shootdown in 046 | A shootdown: nothing was unmapped yet (it exists now in `tlb.rs`) |
| Join | Waits for the reap | Returning at exit: the stack may still be in use |
| Stopping the system | An NMI to the others | A normal interrupt: a CPU with interrupts off would not stop |

Entry 046 also records that rules 1 and 3 could be broken without any test failing. The boots that hung did so only sometimes. That is why both are now checked by code (`rule_1_holds`, `rule_3_holds`) and not only by tests.

### See it work

```
make smp64-test
```

This boots the kernel three times, with 20, 2 and 1 CPUs, and checks each serial log (`build/smp64-20.log`, `-2.log`, `-1.log`). It takes about 20 seconds (a comment in the Makefile says so). On more than one CPU the expected line is:

```
[selftest] smp: threads ran on all 20 CPUs at once; 40000 hand-offs between two threads, none lost; nothing leaked
```

and on one CPU:

```
[selftest] smp: 1 CPU; 40000 hand-offs between two threads, none lost; nothing leaked
```

To try it yourself, `make run64 RUN_CPUS=1` or `RUN_CPUS=2` boots with that many CPUs (entry 046).

### Read more

- [046 Threads on Every CPU](../docs/journal/046-threads-on-every-cpu.md)
- [153 A lock per CPU's run queue](../docs/journal/153-cpu-locks.md)

---

## 5. A run queue and a lock per CPU

### The idea

One queue shared by all CPUs is simple, but every CPU must take the same lock to choose its next thread. With many CPUs they wait for each other. Most kernels therefore give each CPU its own **run queue**. A thread is put in one CPU's queue; that CPU usually runs it. This brings two new questions:

- **Placement**: when a thread wakes up, which CPU's queue does it go into?
- **Balance**: what if one CPU's queue is long and another CPU is idle?

### An analogy

A supermarket with one checkout line per till, instead of one long snake line. Fewer people bump into each other, but now someone must choose a line, and a till whose line is empty should be able to call people over from a long one.

Where it stops: shoppers choose their own line. In the kernel, the waker chooses for the woken thread, and an idle CPU can take a thread from another CPU's queue without asking it.

### How TheTaaJ does it

This came in two steps: **queues first, locks later**.

**Entry 129: a queue per CPU, still one lock.** Placement is in this order:

1. This CPU, if it is idle.
2. Else the CPU the thread last ran on, if idle.
3. Else any idle CPU.
4. Else the CPU running the least important thread, if the new one is more important.
5. Otherwise the thread goes "home": the allowed CPU with the fewest threads waiting.

Steps 1 to 4 are `offer_from` (shown in section 6). Step 5 is `home`:

`kernel/kernel64/src/sched.rs:1185-1194`
```rust
    fn home(&self, affinity: CpuSet, last: usize) -> usize {
        let count = self.cpu_count();
        let last = if last < count { last } else { 0 };
        (0..count)
            .map(|n| (last + n) % count)
            .filter(|&c| affinity.contains(c))
            .min_by_key(|&c| self.cpus[c].waiting.load(SeqCst))
            .unwrap_or(last)
    }
```

Rust notes: this is an **iterator chain**. `(0..count)` produces 0, 1, 2, ... Each `.map`, `.filter` and `.min_by_key` makes a new step in a pipeline, and nothing runs until the end asks for a value. Here: start counting at the last CPU, keep only CPUs the thread may run on (`affinity`, section 9), and pick the one with the fewest waiting. `.unwrap_or(last)` gives `last` if the filter left nothing.

**Choosing.** When a CPU picks its next thread, it does not look only in its own queue. It takes **the oldest of the most important threads across all queues**. Entry 129's bug 1 shows why: when each CPU looked at its own queue first, a fairness test gave one thread 1497 ms of CPU and the others 819-839 ms. Entry 244 tested the "own queue first" idea again and rejected it again: with services that keep one queue never empty, busy threads got 2000/667/667/666 ms instead of 1000 each. That case is now a host test, `busy_threads_share_the_cpus_though_services_keep_one_queue_never_empty` (`sched.rs:2243`). Entry 244 also measured that the rule already keeps threads mostly on their own CPUs (134 local takes against 25 from elsewhere).

To find "the most important" fast, each queue keeps a 64-bit **occupied mask**: bit *n* set if level *n* has anyone waiting. The lowest set bit is the most important level, found with one instruction:

`kernel/kernel64/src/sched.rs:397-409`
```rust
    fn best_for(&self, cpu: usize, bound: u64) -> Option<(usize, usize)> {
        let max = level_of_key(bound);
        let mut left = self.occupied & (u64::MAX >> (63 - max));
        while left != 0 {
            let level = left.trailing_zeros() as usize;
            if let Some(at) = self.levels[level].iter().position(|entry| entry.affinity.contains(cpu)) {
                // Each level is in key order: a later one is no earlier.
                return (key(level, self.levels[level][at].joined) <= bound).then_some((level, at));
            }
            left &= left - 1;
        }
        None
    }
```

`trailing_zeros` counts the zero bits below the lowest set bit: that is the most important level with anyone in it. If no thread there may run on this CPU (affinity), `left &= left - 1` clears that bit and the loop tries the next level. `bound` is the key a candidate must beat (section 14 shows where it comes from).

(Entry 124's bug 2 measured 130 ns per switch before this mask and about 45 ns after.)

**Entry 153: a lock per CPU queue.** Now each CPU's queue has its own lock. Several things had to change:

- **Peek, then lock one.** Each queue publishes the key of its best thread in an atomic (`publish`, `sched.rs:1090-1094`). A choosing CPU reads all the keys without locks, then locks only the queue whose key is best.
- **RUNNABLE plus `rq`.** "Ready" and "Running" became one kind, RUNNABLE, plus `rq`: which CPU the thread is on. Linux does the same.
- **The `leaving` flag** of rule 1 replaced holding the lock across the switch.
- **A lock order.** Deadlock happens when CPU A holds lock 1 and wants lock 2 while CPU B holds lock 2 and wants lock 1. TheTaaJ's order: first a thread's settings lock, then CPU locks in numeric order. When a CPU holding its own lock needs a **lower**-numbered one, it only tries, 64 times:

`kernel/kernel64/src/sched.rs:2069-2085`
```rust

    /// CPU `other`'s lock, taken while `held`'s is held: waited for if
    /// `other` is the higher number, else only tried (see "Locks").
    fn lock_second(&self, held: usize, other: usize) -> Option<Guard<'_>> {
        let lock = &self.cpus[other].local;
        if other > held {
            return Some(lock.lock());
        }
        for _ in 0..TRIES {
            if let Some(guard) = lock.try_lock() {
                return Some(guard);
            }
            hint::spin_loop();
        }
        None
    }

```

`TRIES` is 64 (`kernel/kernel64/src/sched.rs:581`). If it gives up, it returns `None`, the queue is passed over, and the CPU sets its own "choose again" flag. `schedule_as` then tries a few more times (`RETRIES = 4`, `threads.rs:1033`). That came from bug 6 of entry 153: a CPU that passed over a queue kept its old thread for a whole slice, and a woken thread waited 15 ms instead of 1-7 ms. The principle is written as **"Nobody sleeps with work waiting"**: an idle CPU must never halt while any queue it could take from has a thread.

`Guard<'_>` is a lock guard that borrows the lock. `'_` is a **lifetime**: it tells the compiler that the guard must not outlive `self`. `hint::spin_loop()` emits the CPU's `pause` instruction, which tells the CPU "I am spinning", saving power and helping the other hyper-thread.

**Entry 291 (K195): one counter is fine.** The join counter (how many threads are runnable in total) is a single shared atomic. Entry 291 measured it on 8 and 12 CPUs with `SCHEDBENCH_CPUS="8 12" make schedbench64-test` and kept it: per-CPU counters broke fairness (a loaded wake took 4207 us against 30 us).

### Why this way

From entries 129, 153, 244 and 291:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Choosing | Oldest of the most important, across all queues (129) | Own queue first: 1497 ms against 819-839 ms (129, bug 1); 2000/667/667/666 ms (244) |
| Who runs a woken thread | The idle CPU that is told takes it (129) | Leaving it in the waker's queue for later |
| Home queue | Fewest waiting (129) | Always the last CPU: one busy CPU would collect a long queue |
| Order of work | Queues first, locks later (129, 153) | Both at once: two kinds of bug mixed together |
| Finding the best queue | Peek at published keys, then lock one (153) | Lock every queue to look: every choice would take all locks |
| Ready and Running | One kind, RUNNABLE, plus `rq`, as Linux (153) | Two kinds: a state change for every switch, under a lock |
| Rule 1 | `leaving` flag (153) | A lock held across the switch |
| Where a thread is queued on yield | Its own CPU (153) | Anywhere: it would leave its warm caches for nothing |
| Freeing an exited thread | Stack freed before the policy forgets it (153) | The other order: `join` returned before the stack was back (bug 9) |
| Lower-numbered locks | Only tried, 64 times (153) | Waited for: a deadlock against a CPU locking in the other order |
| A global lock for the thread directory | A separate directory lock that no switch takes (153) | The scheduler locks: every lookup would slow switches |
| Total runnable count | One shared counter (291, K195) | Per-CPU counters: fairness broke (4207 us against 30 us loaded wake) |

### See it work

The host tests for these rules are in `sched.rs`; entry 153 recorded 47 of them then (`cargo test ... sched::` as in section 1). Today `sched.rs` holds 62.

Entry 153's measurements, from `make schedbench64-test` (section 15): a yield on 2 CPUs took 352-470 ns and on 4 CPUs 314-329 ns, about half of before; fairness stayed at 985-1002 ms per thread.

### Read more

- [129 A run queue per CPU (part 1)](../docs/journal/129-run-queues.md)
- [153 A lock per CPU's run queue](../docs/journal/153-cpu-locks.md)
- [244 A thread on its last CPU: not needed](../docs/journal/244-k101-last-cpu.md)
- [291 K195 measured and closed; K191's several timers](../docs/journal/291-sched-2.md)

---

## 6. Telling an idle CPU: the reschedule interrupt and tickless idle

### The idea

CPU 1 is idle, halted in `hlt`. CPU 0 wakes a thread and puts it in a queue. How does CPU 1 find out? If it only looks at its next tick, the thread waits up to 10 ms. The fix is an **inter-processor interrupt** (IPI): CPU 0 sends a small interrupt to CPU 1, which wakes it from `hlt` at once. The interrupt carries no data. It only says "look again".

The other half: an idle CPU that has nothing to do does not need a tick at all. Waking it 100 times a second only to find nothing wastes power and, under a virtual machine, host CPU time. **Tickless idle** stops the tick while a CPU idles and arms the timer only for the next real deadline.

### An analogy

A doorbell. Without it, you would have to walk to the door every ten minutes to see if someone is there. With it, you sit until it rings. Tickless idle is taking the battery out of the alarm clock while you are asleep with nothing planned.

Where it stops: a doorbell rings only once per visitor, but two CPUs could ring the same idle CPU at once for two threads, or ring it after it already woke. TheTaaJ deals with that by a "promise" flag (below).

### How TheTaaJ does it

**Entry 047: the reschedule interrupt.** It uses vector 0xF0:

`kernel/kernel64/src/arch/x86_64/platform.rs:49-53`
```rust
/// Raised on a CPU by another CPU, to say: there is a thread in the
/// queue for you. The interrupt carries nothing; arriving is all it
/// does, because every interrupt ends by asking the scheduler whether
/// to switch.
pub const RESCHEDULE_VECTOR: u8 = 0xF0;
```

Its handler does nothing special. It ends like any interrupt, and `interrupt_done` calls `preempt_if_needed` (section 2):

`kernel/kernel64/src/arch/x86_64/platform.rs:415-419`
```rust
        RESCHEDULE_VECTOR => {
            interrupts::poked();
            apic::end_of_interrupt();
            interrupts::interrupt_done();
        }
```

The message sent through the local APIC is "fixed delivery, vector 0xF0". `smp.rs` builds it with `interrupt_message`, and a host test checks the bits: `assert_eq!(interrupt_message(0xF0), 0x40F0)` (`kernel/kernel64/src/smp.rs:411`). Chapter 03 explains the APIC's message format.

The **policy decides** which CPU to tell. It does not send anything itself (it has no hardware in it). It writes the CPUs to tell into a set called `pokes`. The mechanism later takes the set and sends:

`kernel/kernel64/src/threads.rs:504-509`
```rust
fn tell_idle_cpus(policy: &Scheduler, cpu: usize) {
    let cpus = policy.take_pokes().without(cpu);
    if !cpus.is_empty() {
        arch::interrupt_controller().send(cpus, arch::irq::CrossCpu::Reschedule);
    }
}
```

`take_pokes` reads the set and clears it in one step (in 047 this was done with `mem::take`, which replaces a value with its default and returns the old one).

The choice of CPU is `offer_from`. An idle CPU is **claimed** by setting its `reschedule` flag with a compare-and-swap. That flag is the promise: "a thread is coming for you". Only one waker can win the swap, so two wakers do not send two threads to one CPU believing it is free. If no CPU is idle, the waker looks for a **victim**: the CPU running the least important thread, by key.

`kernel/kernel64/src/sched.rs:1217-1260` (trimmed)
```rust
    fn offer_from(&self, offered: u64, affinity: CpuSet, cpu: usize, last: usize, ask: bool) -> Option<usize> {
        let count = self.cpu_count();
        let allowed = |c: usize| c < count && affinity.contains(c);
        let claim = |c: usize| {
            let this = &self.cpus[c];
            allowed(c)
                && this.idling.load(SeqCst)
                && if ask {
                    this.reschedule.compare_exchange(false, true, SeqCst, SeqCst).is_ok()
                } else {
                    !this.reschedule.load(SeqCst)
                }
        };
        let order = [cpu, last].into_iter().chain((0..count).map(|n| (cpu + n) % count));
        for c in order {
            if claim(c) {
                if ask && c != cpu {
                    self.pokes.insert(c);
                }
                return Some(c);
            }
        }
        let mut victim: Option<(usize, u64)> = None;
        for c in (0..count).map(|n| (cpu + n) % count) {
            // ...
            let theirs = this.running_key.load(SeqCst);
            if theirs > offered && victim.is_none_or(|(_, worst)| theirs > worst) {
                victim = Some((c, theirs));
            }
        }
        let (chosen, _) = victim?;
        // ...
        Some(chosen)
    }
```

The `order` line is the placement order of section 5: this CPU, the last CPU, then all CPUs starting from this one.

Rust notes: `compare_exchange(false, true, ...)` is an atomic "if it is false, make it true, and tell me if that worked". It is the building block of most lock-free code. `victim?` returns `None` from the whole function at once if `victim` is `None`; the `?` operator is Rust's short way to pass "nothing" or an error up.

The idle CPU must not miss a thread that arrives just as it decides to sleep. That is rule 2 again: in `pick_next_as`, a CPU about to idle first says so (`this.idling.store(true, SeqCst)`), then a memory fence, then looks once more at all the queues. A host test, `a_cpu_about_to_idle_takes_a_thread_woken_as_it_looked` (`sched.rs:3207`), checks this.

The tick stays as a **safety net**: even if an interrupt were lost, the idle CPU would look again at its next tick. (Since K72, below, an idle CPU other than CPU 0 has no tick. The net is then CPU 0's tick: an idle CPU 0 looks at every queue's published head at each tick, and takes a thread left waiting in any of them.)

Entry 047 measured the gain. A thread woken by a busy CPU ran on an idle one after a median of 207-459 us with the interrupt, against 2841-4801 us without it.

**Entry 181: idle polling, tried and undone.** Under KVM inside another virtual machine (nested), a cross-CPU wake cost 25-56 us, mostly the cost of a virtual interrupt. Entry 181 tried letting idle CPUs spin and poll their queue for 50, 100 or 200 us before halting, so that a thread arriving soon would need no interrupt. It gave no measurable gain and was undone. There is no idle polling in the current code.

**Entry 252 (K72): idle CPUs stop ticking.** When a CPU other than CPU 0 goes idle, it stops its periodic tick and arms the timer only for the next sleeper due:

`kernel/kernel64/src/threads.rs:412-422`
```rust
fn stop_ticks_while_idle() {
    let cpu = arch::cpu();
    if cpu == 0 {
        return;
    }
    let were_enabled = arch::disable_interrupts();
    arch::timer_stop_ticks();
    STOPPED_IDLE[cpu].fetch_add(1, Ordering::Relaxed);
    arm_for_sleepers(policy());
    arch::restore_interrupts(were_enabled);
}
```

CPU 0 keeps ticking because it keeps the system's time. When the idle CPU is woken (by a reschedule interrupt or its timer), `schedule_as` starts with `arch::timer_resume_ticks()`: the chosen thread needs its slice counted. Entry 252 also fixed a race that sometimes mixed the shell's greeting with boot output.

**sched-13 (K?-cpu2-idle): the last look, with interrupts masked up to the halt.** Twice, AArch64's 4-CPU boot had a CPU that ran none of the self-test's four spinning threads. The cause was a gap between the idle loop's last look and its halt. The idle loop used to:
1. look at its `reschedule` flag, with interrupts on;
2. stop its ticks;
3. halt.

An interrupt between 1 and 3 runs `schedule` on the way out (section 2). Suppose that while it runs, another CPU claims this one again, and marks it in `pokes` to be interrupted. `schedule` ends with `tell_idle_cpus`, which collects the marks and leaves out its own CPU: "it is not halted, and will look". But then it returns past the look, and halts. The CPU sleeps with its promise set, so every later offer passes it over, and no interrupt is coming. Step by step:

| # | CPU 0 | CPU 1 (idle, ticks stopped) |
|---|---|---|
| 1 | | looks: no request |
| 2 | claims CPU 1 for thread A, interrupts it; then takes A itself | |
| 3 | | takes the interrupt after its look: `schedule` finds nothing |
| 4 | claims CPU 1 again for thread B, marks it in `pokes` | |
| 5 | finds `pokes` empty: sends nothing | collects its own mark: sends nothing |
| 6 | | returns past its look, and halts, claimed |

The fix makes the look the last thing before the halt, with nothing able to run in between. The loop is now `Scheduler::idle_round`, in the library so that the host tests can drive it, with the CPU's part behind a trait, `IdleCpu`:

`kernel/kernel64/src/sched.rs` (`idle_round`, trimmed)
```rust
        here.disable_interrupts();
        compiler_fence(SeqCst);
        if self.reschedule_pending(cpu) {
            here.enable_interrupts();
            here.preempt();
            return;
        }
        here.stop_ticks();
        here.halt();
        here.enable_interrupts();
```

`halt` is `arch::halt_masked`. On x86 it is `sti; hlt`: the `sti` takes effect only after the next instruction, so no interrupt can come between the two. On AArch64 it is a `wfi` with interrupts still masked. A pending interrupt ends a `wfi` even when it is masked, and is taken when the loop unmasks right after. Either way an interrupt that comes after the look ends the halt at once, and the next turn looks again.

Rust note: `compiler_fence` emits no instruction. It stops the compiler from moving memory accesses across it. `disable_interrupts` is inline assembly marked `nomem`, which tells the compiler it touches no memory, so without the fence the compiler could load `reschedule` before the mask.

The host test `an_idle_cpu_never_halts_claimed` plays CPU 0's moves at every point where CPU 1 lets interrupts in. A copy of the old loop loses CPU 1 (asserted, to show the bug); `idle_round` never does.

On the PC this race could only delay a thread by up to a tick, because CPU 0's tick is the safety net above. On AArch64 the 4-CPU self-test, which waits for every CPU to run a spinner, showed it as a failure. The same branch also put a `dsb ishst` before AArch64's cross-CPU interrupt (chapter 17).

#### Deeper idle states: mwait (idle-loop-1, K157)

A PC idles in its shallowest state with `hlt`. Deeper states (C2, C3, ...) save more power but take longer to leave. Which states a CPU has is in ACPI (`_CST`), so the power service reads it. The kernel takes only a small checked table of halt and mwait states (`kernel64::idle`, Track C's `idle-states-1`). The idle loop chooses from it:

- **Which state.** `idle::choose` takes the deepest state that pays for itself before this CPU's timer is due, and whose exit latency is at most 200 µs. The timer is K72's: the first sleeper's time, or the next tick (CPU 0 only). With no timer set, it takes the deepest allowed state.
- **Arming before the look.** `mwait` sleeps until a watched cache line is written, or an interrupt is pending. `IdleCpu::arm` watches this CPU's `reschedule` (`monitor`) with interrupts masked, before the last look. A request written after the arming ends the sleep, and one written before it is seen by the look. The cross-CPU interrupt is still sent, so the order is right without relying on it.
- **A line of its own.** `reschedule` is alone on its 64-byte cache line (`OwnLine`). Otherwise every offer's write to the fields beside it would wake the mwait for nothing.
- **Never waiting on a writer.** The loop reads the table with `try_read`, which gives up if the power service is writing it. A masked CPU spinning on a preempted writer could wait as long as that writer did. It then halts, and reads again next time.
- `mwait` runs with interrupts masked and ECX bit 0, so a masked interrupt ends it. Like AArch64's `wfi`, it is taken when the loop unmasks. With no table, under TCG (no MONITOR), and on AArch64, nothing changes.

#### The CPU's speed: P-states (perf-loop-1, K157)

A CPU that is not busy can run slower and save power; one that is busy should run fast. The speeds a PC's CPU has are in ACPI (`_PSS`), so the power service reads them, and the kernel takes only a small checked table (`kernel64::perf`, Track C's `pss-2`). The scheduler chooses an entry from it for each CPU (`perf::governor`):

- **The load is time.** `threads::charge` adds the nanoseconds each CPU spent on threads other than its idle thread. A tick sample would not do: under tickless idle, an idle CPU ticks only when it is busy.
- **The rule** is Linux's schedutil: 1.25 × the speed the CPU ran at × its busy share, then the slowest entry at least that fast. The power profile chooses the policy: performance is always the fastest allowed, saver never goes past the middle entry, and balanced uses the rule.
- **Once per window** (10 ms to 100 ms), at the tick or when the CPU leaves its idle thread. IA32_PERF_CTL is written only when the entry changes.
- **The boost.** When an interactive thread (`abi::sched::INTERACTIVE`) is chosen on a CPU coming out of idle, that CPU goes to the fastest allowed entry for one window, so typing never waits for the rule to climb. A thread chosen out of idle again within 100 ms of its last time does not boost. A periodic waker, such as the sound services, would otherwise hold the CPU fast while sound plays.
- The table is read with `try_read`, never waiting on its writer. With no table (QEMU, KVM, HWP, AArch64), nothing changes.

#### Work ahead: frames zeroed while idle (spawn-6, K212)

Before the masked part, after the debug log's queue, the idle loop does work ahead (`IdleCpu::work_ahead`). It zeroes one frame per step into a small per-CPU pool (`kernel64::memory::ahead`, 32 frames), filled only while memory is plentiful. A page fault on that CPU then takes a ready frame (`mm::zeroed_program_frame`). Between steps interrupts are on, so a woken thread waits for one frame's zeroing at most (about 0.4 µs). The gain for small programs is small (journal NNN-spawn-6 has the numbers), and it is **off by default** (`AHEAD` is 0 without the kernel's `zero-ahead` feature). The night's `schedbench` run with it on decides.

### Why this way

From entries 047, 181 and 252:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What the interrupt carries | Nothing; its arrival is the message (047) | A message with the thread to run: the queue already says that |
| Who chooses the CPU | The policy, which leaves `pokes` (047) | The mechanism: the choice could then not be host-tested |
| Which idle CPU | The first not already promised a thread (047) | Any idle CPU: two wakers could send two threads to one |
| Busy CPUs | Not interrupted for an equal thread (047) | Preempting them: wasted switches. (A more important thread does preempt, since entry 124.) |
| When to send | Before unlocking (047) | After: the idle CPU could be claimed by someone else between |
| The tick | Kept as a safety net (047) | Relying only on the interrupt: one lost interrupt would hang a thread |
| Vector | 0xF0, high priority class (047) | A low vector: it would wait behind device interrupts |
| Idle polling | Not kept (181) | 50/100/200 us of polling: no measurable gain under nested KVM |
| Idle CPUs' tick | Stopped, except on CPU 0 (252) | 100 interrupts a second each for nothing |
| The idle loop's last look | With interrupts masked, up to a halt that keeps them masked (sched-13) | With interrupts on: an interrupt between the look and the halt could leave the CPU halted, claimed, with nobody to interrupt it |
| Deeper idle states | The deepest whose residency fits the time to the CPU's timer, exit at most 200 µs; `monitor` armed before the last look (idle-loop-1) | Always the deepest: a short sleep would cost more to leave than it saved. Armed at the halt: a request between the look and the arming would be slept through |
| The CPU's speed | By busy time per window, 1.25 × the current speed × the busy share; a boost for an interactive thread out of idle (perf-loop-1) | Tick samples: an idle CPU without ticks would read busy. 1.25 × the fastest speed: the load is not scaled by speed, so a CPU busy at its slowest would climb too slowly |

### See it work

Every boot with more than one CPU prints this line (from line 215 of `kernel/kernel64/src/selftest/system.rs`):

```
[selftest] wake-ups: a thread woken by a busy CPU ran on an idle one {median} us later (median of {ROUNDS}; slowest {slowest} us; {told} interrupts between CPUs, {judged} rounds with a CPU idling)
```

That is the format string from the code; the braces are filled in at run time. Entry 047 recorded a run of this test as "243 us later (median of 40; slowest 4397 us; 41 interrupts between CPUs)", before the last part was added. The numbers vary from boot to boot, and the test does not judge the rounds in which the other CPUs were busy. With one CPU the line is `[selftest] wake-ups: 1 CPU, so nobody to tell`. `scripts/check-boot.sh` checks both forms.

The tickless idle prints this line, with its own count (from line 116 of `kernel/kernel64/src/selftest/system.rs`):

```
[selftest] idle CPUs: at most 2 timer interrupts each in 50 ticks (K72)
```

The test fails at 25 or more. Before entry 252 the number was 50 (every tick); entry 252 measured 2.

All of these are in `make smp64-test` and `make boot64-test`.

### Read more

- [047 One CPU Taps Another on the Shoulder: the Reschedule Interrupt](../docs/journal/047-one-cpu-taps-another.md)
- [181 Waking a thread on another CPU under KVM: measured, not fixed](../docs/journal/181-kvm-wake.md)
- [252 Idle CPUs stop ticking](../docs/journal/252-sched-wake-idle.md)

---

## 7. Threads in a program

### The idea

Until entry 095, every user program had exactly one thread. Real programs want more: a compiler that uses all CPUs, a server that answers several clients. A **user thread** is a kernel thread that runs in the program's address space, in ring 3. All the threads of one process share its memory and its handles, but each has its own registers and its own user stack.

Each thread also needs a little private memory: **thread-local storage** (TLS), for things like C's `errno`. The CPU helps with one register that each thread can point at its own block: the **thread pointer**. On x86_64 it is the FS segment base; on AArch64 it is `TPIDR_EL0`.

Threads that share memory need a way to wait for each other without spinning. That is the **futex** (section 11). Entry 095 brought the first version.

### An analogy

A process is a flat, and threads are the people living in it. They share the kitchen and the fridge (memory) and the keys (handles), but each has their own diary (registers) and their own shelf (stack and TLS).

It stops being accurate in how they end: in TheTaaJ, if any one person calls `exit`, everyone leaves the flat at once.

### How TheTaaJ does it

The calls, from the ABI crate (`kernel/abi/src/lib.rs`): THREAD_CREATE is 26, THREAD_EXIT 27, THREAD_POINTER 28, FUTEX_WAIT 29, FUTEX_WAKE 30. A process may have at most 64 threads:

`kernel/abi/src/lib.rs:1380-1384`
```rust
/// The most threads one process may have at once (THREAD_CREATE says
/// `OutOfMemory` past it). Each has a kernel stack of 60 KiB, which
/// stays the kernel's once made (kernel64's mm.rs says why): a bound on
/// what one program can take that way.
pub const THREADS_MAX: usize = 64;
```

The kernel side of THREAD_CREATE checks its arguments, refuses new threads in a process being killed, and starts a kernel thread that jumps to user mode at `entry` with the given stack:

`kernel/kernel64/src/process.rs:1561-1587`
```rust
pub fn create_thread(entry: u64, stack: u64, argument: u64, pointer: u64) -> Result<u64, Error> {
    if entry >= abi::USER_END || stack >= abi::USER_END || pointer >= abi::USER_END {
        return Err(Error::BadAddress);
    }
    if !stack.is_multiple_of(16) || stack < syscall::ENTRY_STACK_GAP {
        return Err(Error::InvalidArgument);
    }
    let process = current().ok_or(Error::InvalidArgument)?;
    let mut list = process.threads.lock();
    if process.kill_requested() {
        return Err(Error::Interrupted); // ending: no new threads
    }
    if list.len() >= abi::THREADS_MAX {
        return Err(Error::OutOfMemory);
    }
    let stack = stack - syscall::ENTRY_STACK_GAP;
    let thread = threads::try_spawn_in(Some(Arc::clone(&process)), "user", pointer, move || {
        // SAFETY: the address space is the process's own (the switch
        // loaded it). Whether `entry` and `stack` are mapped is the
        // program's business: if not, the new thread faults in user
        // mode, and the process is killed for it, as for any fault.
        unsafe { syscall::enter_user(entry, stack, argument, 0) }
    })
    .ok_or(Error::OutOfMemory)?;
    list.push(thread);
    Ok(thread)
}
```

Rust notes:

- `Result<u64, Error>` is either `Ok(value)` or `Err(error)`. The `?` after `current().ok_or(...)` returns the error early if there is no current process.
- `move || { ... }` is a closure that **moves** the variables it uses (`entry`, `stack`, `argument`) into itself. It has to: it runs later, on the new thread, after this function has returned.
- `Arc::clone(&process)` makes one more shared reference to the process, so the new thread keeps it alive.

The kernel does not check that `entry` and `stack` are mapped. If they are not, the new thread faults in user mode, and the process is killed, as for any bad pointer (chapter 06).

The thread pointer is kept in the thread record and loaded at every switch (in `schedule_as`). A new thread starts with the process's priority, affinity and group (`try_spawn_in`, `threads.rs:529-558`). Kernel stacks of user threads are 60 KiB.

`exit` from any thread ends the whole process. The first exit code wins: `end_current` uses a compare-and-swap on the process's `ending` flag, so a second thread that calls exit at the same time just ends itself (chapter 06 shows the code). Other threads are stopped by a **kill request** (the same flag as `kill`), not by an interrupt sent to their CPUs.

On the user side, `user/src/sync.rs` has a lock built on the futex, with three states: 0 free, 1 held, 2 held and waited for. Only an unlock that finds 2 makes a system call:

`user/src/sync.rs:18-56` (trimmed)
```rust
const FREE: u32 = 0;
const HELD: u32 = 1;
const WAITED_FOR: u32 = 2;

/// A lock with nothing in it: see the top of this file.
pub struct Lock {
    state: AtomicU32,
}

impl Lock {
    // ...
    pub fn lock(&self) {
        if self.state.compare_exchange(FREE, HELD, Ordering::Acquire, Ordering::Relaxed).is_ok() {
            return;
        }
        // Held. From here on it is marked "waited for", even if this
        // thread ends up taking it at once: an unlock then wakes one
        // thread too many, which only costs it a look.
        while self.state.swap(WAITED_FOR, Ordering::Acquire) != FREE {
            let _ = crate::futex_wait(&self.state, WAITED_FOR, 0);
        }
    }
    // ...
    /// Gives the lock back. Only the thread that took it may.
    pub fn unlock(&self) {
        if self.state.swap(FREE, Ordering::Release) == WAITED_FOR {
            crate::futex_wake(&self.state, 1);
        }
    }
}
```

The fast path is one compare-and-swap with no system call. `futex_wait(&self.state, WAITED_FOR, 0)` tells the kernel "put me to sleep, but only if the word still holds 2". That "only if" is how futexes avoid the lost wake-up of section 3. `sync.rs` also has a `Mutex<T>`, which wraps a value and this lock, in the shape of Rust's standard `Mutex`.

The C library builds `pthread_create`, `pthread_join` and the pthread mutexes and condition variables on these calls (`libc/src/threads.rs`). Chapter 12 covers that layer. `pthread_create` ends in `taaj::thread_create(...)` (`libc/src/threads.rs:729`), and gives each thread a 1 MiB stack.

Entry 095 has a note for Rust beginners that is worth repeating. Code that was written for one thread used `Rc` (a reference count that is not atomic) and `RefCell` (borrow checking at run time, not thread-safe). For several threads they become `Arc` and `Mutex`. The compiler enforces this through two marker **traits**: `Send` (a value may be moved to another thread) and `Sync` (a value may be shared between threads by reference). A thread's start function has the type `Box<dyn FnOnce() + Send + 'static>`: a closure, called once, safe to send to another thread, borrowing nothing that could disappear. Functions that never return, like `exit`, have the return type `!`.

### Why this way

From entry 095:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Thread pointer | Points at the thread's own record, set by THREAD_POINTER and loaded at each switch | A system call to read it: TLS would cost a call each time |
| Futex waiters | One list, then 64 hashed queues | A queue per address: memory for every address ever waited on |
| Futex key | (process id, virtual address) | The physical address: needed only for futexes shared between processes, which TheTaaJ does not have |
| Stopping the other threads at exit | A kill request (a flag) | An interrupt to each CPU: the flag is already checked on the way back to user mode |
| A thread's user stack | 1 MiB, from libc | Smaller: C programs expect a large stack |
| Limit | 64 threads a process | No limit: a runaway program could use all kernel stacks |

### See it work

```
make thread64-test
```

This builds a C test program, `threads`, with clang (so it needs clang and lld installed), boots the kernel, and types commands into the shell. The script is `kernel/kernel64/scripts/thread-test.sh`; the log is `build/thread64.log`. It types `with files threads`, `threads exit`, `threads last`, `threads speed` and `threadcheck`, among others. Entry 095 recorded:

```
threads: 30 checks, all passed
```

Since entry 314 the program checks more, and the count is 59. `threads speed` showed four threads 3.6 times as fast as one (0.25 s against 0.07 s). `make aarch64-thread-test` runs the same test on AArch64.

### Read more

- [095 Threads in a program: pthreads for real, on every CPU](../docs/journal/095-threads.md)

---

## 8. CPU time

### The idea

How much CPU time has a program used? There are two ways to count:

- **Sampling**: at each tick, add one tick to whoever is running. Cheap, but wrong for short runs: a thread that always runs between ticks is never counted.
- **Exact counting**: at every switch, read a fine clock, and add "now minus when it started" to the thread that leaves.

### An analogy

Sampling is a manager who walks past every ten minutes and notes who is at the desk. Exact counting is a punch clock: every worker stamps in and out.

It stops being accurate in cost: a real punch clock costs a few seconds each time. In TheTaaJ, reading the clock costs a few nanoseconds, so stamping at every switch is cheap.

### How TheTaaJ does it

Each CPU remembers when its current thread started (`RUNNING_SINCE`). `charge` is called at every switch, before the policy chooses, and at every tick:

`kernel/kernel64/src/threads.rs:331-350`
```rust
fn charge(cpu: usize, now: u64) {
    let since = RUNNING_SINCE[cpu].swap(now, Ordering::Relaxed);
    if since == 0 || now <= since {
        return;
    }
    let ran = now - since;
    // SAFETY: the running thread's record lives while it runs (rule 4).
    let thread = unsafe { &*here() };
    if let Some(process) = thread.process.as_ref() {
        process.add_cpu(ran);
    }
    // Its fair share's virtual time (K99, K100), and the budget it runs
    // on (K97) - its client's while it serves one that has one (K98).
    if let Some(policy) = try_policy() {
        policy.account(cpu, ran);
    }
    if let Some(context) = thread.client.as_ref().or(thread.context.as_ref().map(|(c, _)| c)) {
        context.charge(now, ran);
    }
}
```

`swap(now)` stores the new start time and returns the old one in one step. The difference, `ran`, is added to three places:

1. The **process's** total, `Process::cpu_ns`, an `AtomicU64` (entry 114).
2. The thread's **virtual time** for the fair class (section 12).
3. The thread's **budget** if it has a scheduling context (section 12).

`charge` runs **before** `pick_next`. That way the leaving thread's time is counted before the policy uses that time to decide.

A program reads its own total with the CLOCK call, clock 2 (PROCESS_CPU). In C that is `clock()` and `clock_gettime(CLOCK_PROCESS_CPUTIME_ID, ...)`. `ps` shows it in its CPU column (chapter 06).

### Why this way

From entry 114:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How to count | Exactly, at every switch and tick | Tick sampling: short runs between ticks are never counted |
| When | Before `pick_next` | After: the time would be counted to the wrong thread, or after the decision that needs it |
| Per what | Per process | Per thread: nothing needed it yet; a process is what `ps` and `clock()` show |
| Shown where | One more word in `ProcessEntry` | A separate call |
| How a program reads it | A third clock for CLOCK | A new call |

### See it work

In the shell (any boot with the shell, for example `make run64`):

```
cprimes 24000000 &
ps
```

Entry 114's sample shows lines like `35 init running 0.043 s` (today `ps` also has a HANDLES column; see chapter 06). The boot test checks `ps` output with the pattern `init +running +[0-9]+\.[0-9]{3} s`.

### Read more

- [114 CPU time: what each process has used](../docs/journal/114-cpu-time.md)

---

## 9. Priorities, nice, affinity and inheritance

### The idea

Not all threads matter equally. The keyboard driver should run as soon as a key is pressed, even if a compiler is busy. A **priority** says which thread runs first. Unix uses **nice** values from -20 (most important) to 19 (least important), default 0. A program can be "nice" to others by raising its value.

There are two styles:

- **Strict priorities**: a more important ready thread always runs first.
- **Proportional shares**: more important threads get a bigger share, but everyone gets some.

TheTaaJ started with strict priorities (entry 124) and added shares later (section 12).

**Affinity** says on which CPUs a thread may run, as a bitmask of CPUs. It is used to keep a thread near its caches or away from a CPU.

**Inheritance**: when a program at nice 10 starts another program, the child should also be at nice 10. Otherwise `nice make` would make only `make` nice, not the compilers it starts.

### An analogy

Priorities are a hospital's triage. A patient with a heart attack is seen before one with a sprained ankle, whoever came first. Affinity is a patient who can only be treated in rooms with a certain machine. Inheritance is a whole family arriving together being given the same triage colour.

It stops being accurate with strict priorities: in a hospital, the sprained ankle is seen eventually. With strict priorities, a low thread can wait for ever while higher ones are busy. Entry 124 measured exactly this: two threads at nice 10, with every CPU busy at higher priority, got 0 ms.

### How TheTaaJ does it

The priority type is a small integer:

`kernel/kernel64/src/sched.rs:136-140`
```rust
/// Priorities: lower is more important, as with `nice`.
pub type Priority = i8;
pub const HIGHEST: Priority = -20;
pub const LOWEST: Priority = 19;
pub const DEFAULT: Priority = 0;
```

The system calls are SCHED_SET (45) and SCHED_GET (46). They pass a **level** from 0 to 39, not the nice value itself. Why? System call results are negative on error (chapter 06). A nice of -5 returned as -5 would look like error 5. So `abi::sched::level` maps -20..19 to 0..39 and `abi::sched::priority` maps it back (`kernel/abi/src/lib.rs:551-586`).

Each process has a **ceiling**: the most important priority it may give itself. Only init gets -20; every other process gets 0 (`process.rs:1439`). So an ordinary program can lower its priority but not raise it above 0. Setting **another** process's priority needs a handle to it with the KILL right: whoever may end a process may also slow it down.

The policy for "who gets priority -5" is not in the kernel. It is in init, which reads each service's file:

`user/src/bin/init.rs:418-433`
```rust
const INTERACTIVE_PRIORITY: i64 = -5;
const WATCHED_PRIORITY: i64 = -3;

/// Gives a service the priority its file asks for. init may: its
/// ceiling is the highest, and it started the service (KILL).
fn prioritize(name: &str, priority: servicefile::Priority, process: Handle) {
    let priority = match priority {
        servicefile::Priority::Interactive => INTERACTIVE_PRIORITY,
        servicefile::Priority::Watched => WATCHED_PRIORITY,
        servicefile::Priority::Default => return,
    };
    let level = abi::sched::level(priority);
    if let Err(error) = taaj::sched_set(abi::sched::PROCESS, process, abi::sched::PRIORITY, level) {
        println!("[init] could not give {name} priority {priority}: {error:?}");
    }
}
```

In entry 124 the list was fixed in init's code (kbd, serial, usb, hid, display and shell at -5). Today each service's file says Interactive (-5) or Watched (-3).

Rust note: `match` must cover every possible value. The `Default => return` arm leaves the function early for services that ask for nothing.

**Preemption on wake.** When a thread wakes that is more important than the one running on its CPU, it should run now, not at the next tick. A system call that woke such a thread sets a per-CPU flag, `ASKED`, and at the end of every system call `preempt_if_asked` switches if it is set (`threads.rs:474-498`, called from `syscall.rs` just before returning to user mode). From another CPU, the reschedule interrupt of section 6 does the same job.

**libc.** `nice`, `setpriority`, `getpriority`, `sched_setaffinity`, and `pthread_setaffinity_np` are built on these calls. Here is `nice`:

`libc/src/sched.rs:98-105`
```rust
pub extern "C" fn nice(increment: c_int) -> c_int {
    let Ok(level) = taaj::sched_get(abi::sched::PROCESS, 0, abi::sched::PRIORITY) else { return fail(EPERM) };
    let wanted = (abi::sched::priority(level) + i64::from(increment)).clamp(abi::sched::HIGHEST, abi::sched::LOWEST);
    match taaj::sched_set(abi::sched::PROCESS, 0, abi::sched::PRIORITY, abi::sched::level(wanted)) {
        Ok(()) => wanted as c_int,
        Err(_) => fail(EPERM),
    }
}
```

`let Ok(level) = ... else { ... }` is "let-else": if the value is not `Ok`, run the `else` block, which must leave the function. `extern "C"` makes the function callable from C.

`SCHED_FIFO` and `SCHED_RR` (the POSIX real-time policies) return EPERM: a program may not make itself real-time. Since entry 315, priorities -20 to -1 do behave as a real-time class (section 12), but only init and those it gives such a priority use them.

**CPUs past 64 (K258, `sched-22`).** SCHED_SET's affinity is one `u64`: CPUs 0 to 63, with all ones meaning every CPU. The kernel itself keeps a `CpuSet` of 256 bits (K102), so a machine of 96 CPUs had CPUs a program could not name. SCHED_AFFINITY (88) takes the set as a buffer instead: bit n of byte i is CPU 8i + n, the same order as a C `cpu_set_t` on a little-endian machine. It reads a buffer of any length, but only its first 32 bytes (`abi::sched::AFFINITY_BYTES`, the kernel's 256 CPUs) and only once, through `copy_from_user`:

- **set:** bits for CPUs that are not there are ignored; a set with none that is gets InvalidArgument (EINVAL), not a thread that can never run again;
- **get:** the bits for CPUs not there are 0, and a longer buffer's rest is zeroed. A buffer too short for a CPU of the set is refused (EINVAL), never cut: the program would take the thread for kept to fewer CPUs than it is.

The rules are in two host-tested functions, `smp::affinity_from_program` and `affinity_to_program`. A process's own affinity, which its new threads take, is a `CpuSet` too now. The old 64-bit call means what it did. libc's `cpu_set_t` grew to glibc's 1024 CPUs, and `sched_setaffinity`/`sched_getaffinity` pass the whole buffer, whatever size the program gives.

**Inheritance (entry 130).** A program is started by init, so "the parent" is init, which is at -20. The child must not get init's priority. Instead, the program that **asked** for the child is recorded: MEMORY_CREATE notes the maker's priority on the memory object that holds the program file (chapter 06 explains this path). When init starts the program from that object, the kernel applies it, clamped to the child's own ceiling:

`kernel/kernel64/src/ipc.rs:1008-1016`
```rust
    // A child takes the priority of the one who asked for it - its
    // `nice` (K190, journal entry 130) - the way it takes its memory
    // limit: from whoever made the program file's object, not from init,
    // which loads every program. Never above the child's own ceiling (0):
    // a program at nice 10 starts its children at 10, but the shell, whom
    // init puts at -5, does not start everything at -5.
    if let Some(priority) = inherited {
        loaded.set_sched_priority(priority.clamp(loaded.sched_ceiling(), abi::sched::LOWEST));
    }
```

The clamp keeps the shell's -5 from passing down to every command a user types.

### Why this way

From entries 124 and 130:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Kind of priority | Strict, with preemption on wake (124) | Proportional from the start: simpler first; shares came in entry 315 |
| Who may raise a priority | A ceiling per process; init's is -20, others 0 (124) | Any program: every program would ask for -20 |
| Who may change another process | Whoever holds its KILL right (124) | Anyone: a program could slow down any other |
| Who decides service priorities | init, from service files (124) | The kernel: policy belongs outside it |
| Values in the call | Levels 0-39 (124) | -20..19: negative results look like errors |
| New processes | Start at 0 (124), or the asker's nice (130) | Inheriting init's -20: every program would be important |
| Real-time POSIX policies | SCHED_FIFO/RR refused (124) | Allowed: one runaway program could take a CPU for ever |
| Whose nice a child gets | The program that asked for it, via the memory object (130) | init's: init starts every program |
| How far | Clamped to the child's ceiling (130) | Not clamped: the shell would pass -5 to every command |

The cost of priorities was measured at about 45 ns per switch (entry 124). Bug 2 of entry 124 cost 130 ns until the 64-bit occupied mask (section 5).

### See it work

`make schedbench64-test` (section 15) prints, among others:

```
inherit: a child of a program at nice 7 runs at nice 7
```

Entry 124's measurements, from the same benchmark: a thread woken at nice 10 with every CPU busy ran after 2 us with wake preemption, against 19974 us without; two threads pinned by affinity to one CPU got 1000 and 1999 ms in their windows.

### Read more

- [124 Priorities and affinity: who runs first, and where](../docs/journal/124-priorities.md)
- [130 A child takes its parent's nice](../docs/journal/130-nice-inherit.md)

---

## 10. Fine timers

### The idea

With a 100 Hz tick, the finest sleep is 10 ms. A program that asks for `nanosleep(1 ms)` would sleep 10 to 20 ms. That is bad for audio, games and network timeouts.

There are two ways to fix it:

- **Tickless**: no regular tick at all; the timer is always programmed for the next event.
- **One-shot timers next to the tick**: keep the tick for slices, but when a sleeper's deadline is earlier than the next tick, program the timer to fire exactly then.

### An analogy

The tick is a church bell that rings every hour. If you need to wake at 7:20, the bell does not help: you need an alarm clock set for 7:20. TheTaaJ keeps the church bell and adds alarm clocks.

It stops being accurate in one way: in TheTaaJ, any CPU's alarm clock can wake any sleeper that is due, not only its own.

### How TheTaaJ does it

Entry 128 made deadlines nanoseconds instead of ticks. Each CPU keeps its sleepers in a sorted set (section 3), and `arm_for_sleepers` programs the CPU's timer for the earliest deadline if it comes before the next tick. When any CPU's timer fires, it wakes every sleeper that is due, on any CPU (`wake_sleepers`, `sched.rs:1004-1026`). `ticks()` is now computed from the clock counter, not counted by interrupts (`interrupts.rs:90-97`), so a timer fired early does not count as a tick.

The new calls:

- SLEEP_UNTIL (47): sleep until an absolute time in nanoseconds (`kernel/abi/src/lib.rs:308-313`).
- ALARM gained an interval and a "keep" flag, for `setitimer`.
- FUTEX_WAIT_NS (51, entry 253) and OBJECT_WAIT_FOR_NS (60, entry 293): waits with nanosecond deadlines.

A kernel thread, `alarms`, starts at boot and sends the alarm signals (`alarms::start()` in `main.rs`).

Entry 291 (K191) added POSIX timers in libc: up to 32 per process, run by one libc timer thread. It also added SIGNALS_REFUSE (61), so that the timer thread itself refuses signals meant for the program.

Entry 293 used OBJECT_WAIT_FOR_NS for `poll` and `select`: `poll` with 2 ms now took 2059 us (before: at least 10 ms).

### Why this way

From entry 128:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Kind of timer | One-shot timers next to the tick | Fully tickless: a bigger change; the tick still counts slices (idle CPUs stop it since entry 252) |
| Where sleepers wait | A sorted set per CPU | One global set: one lock for every sleep on every CPU |
| Who wakes them | Any CPU whose timer fires | Only their own CPU: a sleeper waits for that CPU's next interrupt |
| Deadline unit | Nanoseconds | Ticks: 10 ms resolution |
| `ticks()` | From the clock counter | Counted per interrupt: early one-shot interrupts would count as ticks |
| Alarms | One per process | Many: POSIX timers were later built in libc (291) |
| Absolute sleep | A new call, SLEEP_UNTIL | Changing SLEEP: old programs would break |

### See it work

Entry 128 measured `nanosleep(1 ms)` at 1.025 ms (was 10-20 ms), and a `setitimer` every 5 ms rang 12 times in 60 ms. The boot self-test checks that the tick count does not run ahead when timer interrupts are late (the line printed at line 315 of `kernel/kernel64/src/selftest.rs`, from one run):

```
[selftest] late interrupts: 35 ms without any, then 1 came; the tick count moved on by 3 (at least 3) in 35 ms
```

The thread test (`make thread64-test`) and the C library tests (`make libc-test`) exercise the POSIX timers and `poll` timeouts.

### Read more

- [128 Timers finer than a tick](../docs/journal/128-timers.md)
- [291 K195 measured and closed; K191's several timers](../docs/journal/291-sched-2.md)
- [293 `poll` and `select` wait to the nanosecond](../docs/journal/293-poll-ns.md)

---

## 11. Futexes, semaphores and barriers

### The idea

A **futex** ("fast user-space mutex") is the one kernel feature that all user-space locks are built on. It has two operations:

- `wait(address, expected)`: sleep, but only if the 32-bit word at `address` still holds `expected`. The check and the sleep are atomic.
- `wake(address, n)`: wake up to `n` threads sleeping on `address`.

The lock itself lives entirely in user memory. The kernel is called only when a thread must actually sleep or wake someone. Without contention, a lock and unlock cost no system call at all.

On top of futexes, libraries build mutexes, condition variables, **semaphores** (a counter: wait until it is above zero, then take one) and **barriers** (wait until N threads have all arrived).

One more operation helps condition variables: **requeue**. When a condition is broadcast, all waiters wake, and all of them immediately fight for the same mutex. Only one can win. Requeue wakes one and moves the rest, without waking them, onto the mutex's futex. They are woken one at a time as the mutex is unlocked. This avoids the "thundering herd".

### An analogy

A futex is a "do not disturb unless" sign on a hotel door: "wake me only if the number on this board is still 7". If the number already changed, the porter does not let you sleep; you go back and look again. Requeue is a porter who, instead of waking a whole tour group at once for one bus, wakes the first and tells the rest "you are next in line for the next bus".

Where it stops: the kernel does not know what the number means. It only compares it.

### How TheTaaJ does it

The kernel keeps 64 **buckets**. A waiter goes into the bucket chosen by a hash of (process id, address). Since entry 253 (K70) each bucket has its own lock, and each waiter has its own wait queue and an atomic address (so requeue can move it).

`kernel/kernel64/src/futex.rs:74-116` (trimmed)
```rust
pub fn wait(address: u64, expected: u64, deadline: Deadline) -> Result<u64, Error> {
    let expected = u32::try_from(expected).map_err(|_| Error::InvalidArgument)?;
    let pid = process::current().ok_or(Error::InvalidArgument)?.pid;
    let waiter = Arc::new(Waiter {
        pid,
        address: AtomicU64::new(address),
        woken: AtomicBool::new(false),
        queue: WaitQueue::new(),
    });
    {
        let mut waiters = BUCKET[bucket(pid, address)].lock();
        if process::read_user_word(address)? != expected {
            return Err(Error::Changed);
        }
        waiters.push_back(Arc::clone(&waiter));
    }

    let woken = || !waiter.woken.load(Ordering::Acquire);
    let how = match deadline {
        // A deadline gone answers at once (portwait-1): no timer set.
        Deadline::Tick(at) => crate::ipc::wait_until(&[&waiter.queue], (at != 0).then_some(at), woken),
        Deadline::Nanoseconds(at) => crate::ipc::wait_until_ns(&[&waiter.queue], (at != 0).then_some(at), woken),
    };
    if how == Waited::Done {
        return Ok(0);
    }
    // Timed out or killed: leave the bucket - unless a wake chose this
    // waiter meanwhile. Then the wake counted it, and it must not be
    // lost: it is reported as one. A requeue may move it while this
    loop {
        // ...
    }
}
```

The important part is inside the braces: the bucket lock is held while the user's word is read and while the waiter is added. A waker must take the same bucket lock. So a `wake` either comes before the read (and the word has changed, and `wait` returns `Changed`) or after the waiter is in the bucket (and finds it). There is no gap.

After that, the waiter sleeps on its own queue with the generic `wait_any_until(_ns)` of section 3. The `loop` at the end handles a timeout that races with a wake: if a wake already chose this waiter, it counts as woken, not timed out.

Rust notes: `u32::try_from(expected).map_err(...)?` converts a `u64` to a `u32`, and returns InvalidArgument if it does not fit. `(at != 0).then_some(at)` gives `Some(at)` if `at` is not zero, else `None`: zero means "no deadline".

**Requeue** (FUTEX_REQUEUE, 50) locks two buckets. To avoid deadlock it always locks the lower-numbered bucket first (`futex.rs:153-198`). Here is how libc uses it for a condition broadcast:

`libc/src/threads.rs:1433-1450`
```rust
pub unsafe extern "C" fn pthread_cond_broadcast(cond: *mut Condition) -> c_int {
    // SAFETY: the caller's promise.
    let cond = unsafe { &*cond };
    let sequence = cond.sequence.fetch_add(1, Ordering::Release).wrapping_add(1);
    // One woken; the rest moved to the mutex, each woken by the unlock
    // before it (K70) - not all woken at once to fight for the mutex,
    // all but one to sleep again on it. If the sequence moved on
    // meanwhile, or no one has waited yet, everyone is woken.
    let mutex = cond.mutex.load(Ordering::Acquire);
    // SAFETY: a mutex a waiter of this condition held; POSIX has it
    // live while anyone waits with it.
    let moved = !mutex.is_null()
        && taaj::futex_requeue(&cond.sequence, 1, u32::MAX, unsafe { &(*mutex).state }, sequence).is_ok();
    if !moved {
        taaj::futex_wake(&cond.sequence, u32::MAX);
    }
    0
}
```

Waiters moved onto the mutex must later be woken by unlock. So a thread that took the mutex after being moved has to mark it "waited for" (state 2), even if it found it free. Otherwise its unlock would not wake the next moved waiter. Entry 253 found this during design; the function that does it is `acquire_waited` (`libc/src/threads.rs:1109`).

Entry 253 also added:

- **FUTEX_WAIT_NS** (51): a wait with a nanosecond deadline, for `pthread_cond_timedwait` and `sem_timedwait`.
- **Semaphores and barriers** in libc (`libc/src/semaphores.rs`: `sem_wait` at line 78, `sem_post` at 111, `pthread_barrier_wait` at 193), and spin locks.
- **pthread_cancel** (deferred: the thread is cancelled at the next cancellation point) and **pthread_kill**.

Entry 314 went further: THREAD_INTERRUPT (67) lets one thread cut short another thread's kernel wait, so `pthread_cancel` works inside a blocking call, with cleanup handlers run. Robust mutexes (a mutex whose holder died is reported to the next locker) came then too.

**Between programs (K211).** `sched-7` met a futex word in shared memory by its memory object and offset (FUTEX_WAIT_SHARED, FUTEX_WAKE_SHARED), so a mutex two programs map works between them. Robust mutexes between programs came with `sched-23`. Within one program, libc marks a robust mutex "owner died" at `pthread_exit`. But a program that is killed, faults or execs runs none of its own code again, so only the kernel can do it.

So each thread tells the kernel where its list of held robust mutexes is: ROBUST_LIST_SET (89), as Linux's `set_robust_list`. As the thread ends, in its own address space before teardown, `futex::release_robust` walks the list (`kernel64::robust::release`). It marks each word whose owner is that thread `OWNER_DIED`, keeping `WAITING`, and wakes one waiter.

The list is the program's memory, so nothing in it is trusted:

- the walk stops after 2048 entries, at an entry met twice, and at the first read that fails;
- a word is changed only if its owner is the dying thread, by one compare-and-swap;
- the "pending" slot covers a lock half taken or half let go.

A mutex's owner is now the kernel's thread number (`abi::robust::owner_of`), not a number of the program's own, so the kernel can tell it. An entry names its mutex's word rather than lying inside the mutex, so `pthread_mutex_t` kept its size.

### Why this way

From entries 095 and 253 (the reasons in the last two rows are inferred from the code comments):

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Waiter lookup | 64 hashed buckets (095), each with its own lock (253) | One global lock: every futex call on every CPU would meet there |
| Key | (process id, virtual address) (095) | Physical address: only needed for shared memory between processes |
| A waiter's queue | One per waiter (253) | One per bucket: a wake would wake unrelated waiters |
| Broadcast | Wake one, requeue the rest onto the mutex (253) | Wake all: they all fight for the mutex, and all but one sleep again |
| Timed waits | A new call with ns deadlines (253) | Ticks: 10 ms resolution |
| Two-bucket lock order | Lower-numbered bucket first (inferred) | Any order: two requeues in opposite directions could deadlock |
| Cancel | Deferred, plus THREAD_INTERRUPT for waits (253, 314) | Asynchronous cancel: a thread could be stopped while holding a lock |
| Robust mutexes between programs | The kernel walks a list the thread registered, as it ends (K211) | The library alone: a killed program runs none of its code. A list inside the mutex (Linux's): `pthread_mutex_t` would grow, and every program's and Rust's view of it with it |

### See it work

`make thread64-test` checks, among others:

```
500 broadcasts to 8 waiters: every waiter back every time
```

This is entry 253's requeue test, one of the checks of the C program `kernel/kernel64/scripts/threads.c` (line 244).

### Read more

- [095 Threads in a program: pthreads for real, on every CPU](../docs/journal/095-threads.md)
- [253 Futexes by bucket, a broadcast that moves waiters, semaphores and barriers](../docs/journal/253-sched-posix.md)
- [314 A call on the caller's CPU both ways (K192, K199)](../docs/journal/314-sched-5.md)

---

## 12. Classes, fair shares, budgets and scheduling contexts

### The idea

Strict priorities (section 9) have a weakness: a busy important thread starves everything below it. Modern schedulers mix three ideas:

- **Classes.** Some work is real-time and must run first (audio, input). Most work is ordinary and should share. Some is background and should run only when nothing else wants the CPU.
- **Fair shares.** Inside the ordinary class, each thread gets a share of the CPU in proportion to its **weight**. Linux uses a table where each nice step changes the weight by about 1.25, so nice 0 gets about 3 times the CPU of nice 5. The idea of **virtual time** makes this simple: each thread has a clock that runs slower the heavier the thread is. The scheduler always runs the thread whose virtual clock is furthest behind. **EEVDF** (Earliest Eligible Virtual Deadline First), Linux's scheduler since 6.6, adds a **virtual deadline**: virtual time plus one slice. The thread with the earliest deadline runs.
- **Groups.** Fairness between threads lets a program with 20 threads take 20 times more than one with 1 thread. Groups make fairness between programs: a group's threads together get one share.

Separately, a **budget** caps how much CPU something may use: for example, 2 ms in every 10 ms. A **scheduling context** (an idea from the seL4 microkernel) is a budget as a kernel object: a thread runs "on" a context, and its time is charged to it.

### An analogy

Classes are lanes on a motorway: the ambulance lane, the ordinary lanes, and the hard shoulder for slow vehicles. Fair shares are a toll system where heavier vehicles pay more per kilometre, so everyone has paid the same at the end. A budget is a prepaid card: when it is empty, you wait until it is topped up next month.

It stops being accurate for virtual time: there is no real toll. The "price" is only a number the scheduler compares, and nothing is ever paid back.

### How TheTaaJ does it

**Entry 254: the model first.** `policy.rs` has host-tested bookkeeping types: `Budget`, `Fair` (EEVDF), `Groups`, `Class` and `Runqueue`. They were written and tested before the scheduler used them. Today `weight`, `NICE_0`, `Budget` and `SchedContext` are used by the kernel; `Fair`, `Groups` and `Runqueue` remain as tested models. (The header comment of `policy.rs` still says "not yet used by sched", which is no longer true of all of it.)

The weight table is Linux's:

`kernel/kernel64/src/policy.rs:36-45`
```rust
pub const WEIGHTS: [u32; 40] = [
    88761, 71755, 56483, 46273, 36291, 29154, 23254, 18705, 14949, 11916, 9548, 7620, 6100, 4904, 3906, 3121, 2501, 1991,
    1586, 1277, 1024, 820, 655, 526, 423, 335, 272, 215, 172, 137, 110, 87, 70, 56, 45, 36, 29, 23, 18, 15,
];
pub const NICE_0: u32 = 1024;

/// The weight of a nice value, -20 to 19 (clamped).
pub fn weight(nice: i8) -> u32 {
    WEIGHTS[(nice.clamp(-20, 19) + 20) as usize]
}
```

**Entry 315: classes (K99).** The 40 nice values map to 22 levels:

- -20 to -1: **real time**, one level each, first-in first-out within a level.
- 0 to 18: one **fair** level (level 20), ordered by virtual deadline.
- 19: **background** (level 21).

`kernel/kernel64/src/sched.rs:142-154` defines `FAIR = 20`, `BACKGROUND = 21` and `LEVELS = 22`, and `level` (`sched.rs:420-426`) maps a priority to its level.

Each fair thread has a `vruntime`, in microseconds of nice-0 time. `account` is called by `charge` (section 8) with the nanoseconds the thread ran:

`kernel/kernel64/src/sched.rs:816-835`
```rust
    pub fn account(&self, cpu: usize, ns: u64) {
        let mut guard = self.cpus[cpu].local.lock();
        let l = local(&mut guard);
        if l.current.idle || level(l.priority) != FAIR {
            return;
        }
        let many = l.current.group.as_ref().map_or(1, |g| g.runnable.load(SeqCst).clamp(1, MOST_IN_GROUP)) as u64;
        let weight = u64::from(crate::policy::weight(l.priority));
        let more = ns.saturating_mul(u64::from(crate::policy::NICE_0)).saturating_mul(many) / (weight * 1000);
        let v = l.current.vruntime.fetch_add(more, SeqCst) + more;
        let this = &self.cpus[cpu];
        this.floor_running.store(v, SeqCst);
        // Its slice used up, its deadline is renewed, as EEVDF's: until
        // then a thread woken with the same or a later one does not
        // take the CPU (`offer_from`).
        if v >= this.running_key.load(SeqCst) & PLACE {
            this.running_key.store(key(FAIR, v + virtual_slice(l.priority)), SeqCst);
        }
    }
```

The key line is `more = ns * NICE_0 * many / (weight * 1000)`:

- Dividing by 1000 turns nanoseconds into microseconds.
- `NICE_0 / weight` makes the clock run slower for heavy threads. A nice -5 thread (weight 3121) gains about a third of a microsecond of virtual time per real microsecond; a nice 5 thread (weight 335) gains about three.
- `many` is the group's count of runnable threads (entry 315, K100), capped at 64. A program with 4 busy threads has each thread's clock run 4 times as fast, so the 4 together get one share.
- A group may sit in another (`Group::within`, sched-17): a group of processes counts its processes that have a runnable thread, and `many` is the product of the counts on the way out (`Group::scale`), capped at 64. Three processes of two busy threads in one group: each thread's clock runs 6 times as fast, and the group gets one share.
- Groups of processes are capabilities (sched-18). SCHED_GROUP_CREATE (87) makes one inside a group its caller holds, or beside the caller with 0. A program started with `startup::GROUP` and a group handle (the last one handed over) goes in that group - or, through init, with `startup::GROUP` in its run request's `flags` (two bytes since the group moved there: `kind`'s bit 0x08 is K262's STOPPED); without it, the program goes beside its starter, so no program leaves its group by starting another. init and the shell decide who shares a group, not the kernel.
- A group has a **weight** (k100-weight-1, as Linux's cgroup `cpu.weight`): 100 unless set, 1 to 10000, by SCHED_GROUP_WEIGHT (108) on its handle. The groups in one parent share its share in proportion to their weights: 300 and 100 get three quarters and a quarter. `account` multiplies `more` by a **weighing** (`Group::share`, a fixed-point number, 1.0 = 2^32): at each level out, the mean weight of the parent's runnable members over the group's own. The parent keeps the sum of its runnable members' weights beside its count, so the mean is one division. Because the members' rates add up to the count's, the parent as a whole still gets one share: weights split a share, they never make a bigger one. At the default weights every factor is exactly 1 and nothing changes. Setting a weight needs WRITE on the handle, which only the maker of a group *inside a group it holds* gets; a group made beside its maker, or handed to a program at its start, has none. init's service files say `weight N` for the service's group among the services.

`saturating_mul` multiplies but stops at the largest `u64` instead of wrapping around. When the virtual time passes the current deadline, a new deadline is set one slice on. A woken thread whose deadline is earlier than the running thread's preempts it (`offer_from`, section 6, compares keys). A thread that wakes is **placed** within one slice of the queue's current virtual time (`place`, `sched.rs:803-809`), so a thread that slept a long time cannot come back with a tiny virtual time and take the CPU for seconds.

A **key** packs a level and a virtual time into one `u64`, so "more important" and "earlier deadline" become one integer comparison. `PLACE` is the mask for the virtual-time part.

**Entry 315: scheduling contexts (K97, K98).** Two calls: SCHED_CONTEXT_CREATE (68) makes a context with a budget (a capacity per period, the period at most 10 s), and SCHED_CONTEXT_BIND (69) binds a thread to it. The budget is a small struct:

`kernel/kernel64/src/policy.rs:49-63`
```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    pub capacity: u64,
    pub period: u64,
    remaining: u64,
    /// When the next period begins, and `remaining` is `capacity` again.
    refill_at: u64,
    /// Time charged past what was left: paid first from the next
    /// periods. The kernel finds a budget spent only at a tick or a
    /// switch, so a thread runs on a little past it; owed, that time is
    /// waited out after, and over many periods the thread gets exactly
    /// its share (and a server charged to its client's budget, K98,
    /// leaves the client owing).
    owed: u64,
}
```

The `owed` field is worth noticing. The kernel only checks the budget at ticks and switches, so a thread runs a little past its budget. That extra time is remembered and taken from the next period. Over many periods the share is exact.

`charge` (section 8) charges the context. A thread whose budget is spent stops at the next return to user mode and sleeps until the refill:

`kernel/kernel64/src/threads.rs:569-579`
```rust
pub fn throttle_if_spent() {
    let were_enabled = arch::disable_interrupts();
    // SAFETY: as in `set_pointer`.
    let until = unsafe { (*here()).context.as_ref() }.and_then(|(context, _)| context.throttled_until(now_ns()));
    arch::restore_interrupts(were_enabled);
    if let Some(until) = until {
        THROTTLES.fetch_add(1, Ordering::Relaxed);
        sleep_until_ns(until);
    }
}
```

**The client pays (K98).** When a server thread works on a request from a client that has a context, the time is charged to the **client's** context, not the server's. Look again at `charge`: `thread.client.as_ref().or(thread.context...)`. A client cannot escape its budget by sending its work to a server.

### Why this way

From entries 254 and 315 (several reasons are inferred from the code comments, as marked):

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Order of work | Host-tested model first (254), then the scheduler (315) | Writing it straight into the scheduler: hard to test by booting |
| Real-time class | -20..-1, FIFO per priority (315) | All priorities fair: input and audio would wait behind busy work |
| Fair class | EEVDF by virtual deadline (315) | Strict priorities only (124): a busy thread starved those below |
| Weights | Linux's table, nice 0 = 1024 (315) | A new table: Linux's is well tested and known to users (inferred) |
| Waking threads | Placed within a slice (315) | Their old virtual time: a long sleeper would take the CPU for long |
| Fairness between programs | A group's runnable count multiplies virtual time, cap 64 (315, K100) | Per-thread only: more threads, more CPU |
| Groups of programs | Nested groups, the counts multiplied (sched-17, K100) | A second level of queues (`policy::Groups`): a pick per level at every switch |
| A group's weight | The mean weight of the parent's runnable members over the group's own, multiplied into virtual time; the sum kept beside the count, in the same word as the group's own count and weight so each change carries exactly its part (k100-weight-1) | A list of members to sum at each tick: a lock and a walk per tick; a fixed weight given at creation: no lock-free problem, but no change while a group runs |
| Budgets | Scheduling contexts as kernel objects (315, K97) | Per-process limits only: a server could not run on its client's budget |
| Overrun | Owed and paid back (315) | Ignored: a thread would always get a little more than its share |
| Server time | Charged to the client (315, K98) | Charged to the server: clients could escape their budgets through servers |

### See it work

Host tests of the model: `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu policy` (7 tests).

In a boot, `make thread64-test` runs `threadcheck` and checks for these lines:

```
threadcheck: classes and budgets, all passed
threadcheck: a server's time is charged to its client's budget, all passed
```

and a `share (K100): ...` line from `threadcheck share 3 &` and `threadcheck share 1` running at once. Entry 315's numbers: nice 0 against nice 5 got 3.20 : 1 (Linux's weights predict 3.06); a context of 2 ms per 10 ms got 23 %; calls from a client with 5 ms per 50 ms took about 300 ms; a program with 3 threads against one with 1 got 7157 and 7179 (tenths of a second), equal shares.

### Read more

- [254 Budgets, classes and fair shares, tested before they schedule anything](../docs/journal/254-sched-contexts.md)
- [315 Scheduling contexts, classes and shares between processes (K97-K100)](../docs/journal/315-sched-contexts-2.md)

---

## 13. Priority lending and a call on the caller's CPU

### The idea

TheTaaJ is a microkernel: most services (files, network, display) are separate processes, reached by messages (chapter 07). That creates the classic problem of **priority inversion**. An important client sends a request to a server that runs at a low priority. Medium-priority busy threads keep the server from running. So the important client waits for medium work. In 1997 this reset the Mars Pathfinder lander again and again.

The fix is **priority inheritance** (or **lending**): while the server works for the client, it runs at the client's priority.

A second, related trick: when a client calls a server and then waits for the answer, the client's CPU is about to be idle anyway. Running the server **on the client's CPU** (a **synchronous wake-up**) saves a cross-CPU interrupt and keeps caches warm.

### An analogy

A manager (high priority) asks a clerk (low priority) for a document. If the clerk is stuck behind a queue of other people's small jobs, the manager waits for those too. Lending is the manager handing the clerk a "priority" badge for this one job, which the clerk gives back afterwards. A sync wake-up is the manager sitting down and letting the clerk use the manager's own desk, instead of walking to the clerk's office.

It stops being accurate in the hand-back: the kernel gives the badge back automatically, only when the server has no requests left that carry one.

### How TheTaaJ does it

**Entry 308 (K65).** Each thread has its own priority and an optional **lent** one. It runs at the more important of the two (`running(settings.own, settings.lent)`, used at `sched.rs:879-884`). A call's request carries the caller's priority (`ipc.rs`: `let priority = crate::threads::running_priority(); send_lending(...)`). The policy's `lend` sets it:

`kernel/kernel64/src/sched.rs:1183-1197`
```rust
    pub fn lend(&self, id: ThreadId, sender: Option<Priority>, cpu: usize) -> bool {
        let Some(rec) = self.rec(id).filter(|rec| !rec.idle) else { return false };
        let lent = {
            let settings = rec.settings.lock();
            let lent = sender.filter(|&sender| sender < settings.own);
            if lent == settings.lent {
                return true;
            }
            lent
        };
        self.change(id, cpu, |settings| {
            settings.lent = lent.filter(|&lent| lent < settings.own);
            settings.priority = running(settings.own, settings.lent);
        })
    }
```

A loan is only kept if it is more important (lower) than the thread's own priority. `change` (`sched.rs:933-970`) moves the thread within its queue if it is waiting, since its key changed.

The first version lent when the server **received** the request. Bug 1 of entry 308: that is too late. A low-priority server that never gets the CPU never receives anything. So now the loan is given **when the server is woken** by the message, with `wake_all_lending`:

`kernel/kernel64/src/threads.rs:1765-1785`
```rust
    pub fn wake_all_lending(&self, priority: Option<i8>) {
        let Some(priority) = priority else { return self.wake_all() };
        let waiters = self.waiters.lock();
        if waiters.is_empty() {
            return;
        }
        with(|policy, cpu| {
            // The first waiter is woken onto this CPU (K192): the caller
            // waits for the answer next, and this CPU then runs it. The
            // others - a pool's other threads, which will find the
            // message taken - are woken as any.
            for (n, waker) in waiters.iter().enumerate() {
                policy.lend_more(waker.id(), priority, cpu);
                if n == 0 && policy.wake_by_sync(waker, cpu) {
                    SYNC_WOKEN[cpu].store(RELEASE_NOW, Ordering::Relaxed);
                } else {
                    policy.wake_by(waker, cpu);
                }
            }
        });
    }
```

Bug 2 of entry 308: a fast path that copies a message straight into a waiting receiver skipped the loan. It was fixed by keeping the priority with the waiting receiver (`Waiting.priority`).

The loan is given back when the server has no request left that carries one (`serve_at` and `served`, `threads.rs:683-734`).

**Entry 314 (K192, K199): the call on the caller's CPU.** The `wake_by_sync` above puts the first woken server thread on **this** CPU (`enqueue_sync`, `sched.rs:1149-1161`), where the client is about to wait. `SYNC_WOKEN` remembers it. When the client then blocks waiting for the answer, the CPU runs the server at once. If the client does not block soon, `sync_release` (`sched.rs:1167-1179`) lets the server go to another CPU after all, at the latest at the next tick (`RELEASE_NOW`/`RELEASE_HELD` in `threads.rs`). A server's answer holds its caller a little longer: until the end of the first system call made 10 us after it (`SYNC_HOLD_NS`; until sched-30, the end of the very next call, which a server that closed a channel before waiting reached too soon). `Thread::serving` records which client a server thread is working for.

Entry 314 measured `channel_call` on 2 CPUs: 38-58 us before, 7-9 us after, the same as on 1 CPU.

### Why this way

From entries 308 and 314 (the first and last rows' reasons are inferred):

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What is lent | The caller's running priority, carried by the request (308) | Nothing: inversion, as measured below (inferred from the measurement) |
| When it is lent | When the server is woken (308, bug 1) | When it receives: a starved server never receives |
| The direct copy path | Carries the priority too (308, bug 2) | Skipping it: the loan was lost there |
| Giving it back | When no request with a loan is left (308) | At the reply: a server with several requests would drop too early |
| Waking for a call | Onto the caller's CPU (314) | Any idle CPU: a cross-CPU wake cost 38-58 us against 7-9 us |
| If the caller does not wait | Released at the next tick at the latest (314) | Kept on the CPU: the server could wait behind a busy caller |

### See it work

`make thread64-test` runs `threadcheck`, which sets up a server at nice 19 and four busy threads at nice 5, and checks:

```
threadcheck: a server is lent its client's priority, all passed
```

Entry 308's numbers: a plain request (no loan) got no answer within 200 ms; a call was answered in 76 us, then in 31 us. Host test: `a_lent_priority_is_run_at_and_given_back` (`sched.rs:2837`). The sync-wake host tests are at `sched.rs:2149`, `2166` and `2182`. `make ipcbench64-test` measures calls between processes.

### Read more

- [308 K65: a server lent its client's priority for a call](../docs/journal/308-lent-priority.md)
- [314 A call on the caller's CPU both ways (K192, K199)](../docs/journal/314-sched-5.md)

---

## 14. Yield

### The idea

`yield` (`sched_yield` in POSIX) means: "I can wait; let someone else run now if they want to". It should put the caller at the back of the line for its priority. If no one else is waiting, the caller keeps running.

### An analogy

Holding a door for the next person. If nobody is there, you walk through.

It stops being accurate under fair scheduling: there the "line" is ordered by deadline, not arrival, and a yielding thread may still have the earliest deadline. Then "back of the line" needs a special rule.

### How TheTaaJ does it

`yield_now` is `schedule_as(true)` (`threads.rs:755-757`), which calls `pick_next_yielding` instead of the normal pick. Entry 331 found a bug in that path. Under EEVDF, a thread that yielded but still had the earliest deadline was chosen again at once. The boot self-test, two threads that print `a` and `b` and yield, printed `aaabbb` and the kernel panicked.

The fix is in how far the yielding thread may "stay". `pick_next_as` computes a **bound**: the key a waiting thread must beat to take the CPU.

`kernel/kernel64/src/sched.rs:1780-1790`
```rust

    /// `pick_next` for a thread that yields: it goes to the back of its
    /// level's queue (the rules at the top), so any waiting thread of
    /// its level or a more important one takes the CPU. A fair thread
    /// does not keep it for an earlier deadline, as it does at a tick
    /// (`bound`): it asked to give it up. (Linux's EEVDF does the same
    /// by moving a yielding task's deadline a slice on.) Its virtual
    /// time is not changed: the next choice is as fair as before.
    pub fn pick_next_yielding(&self, cpu: usize) -> Option<(Switch, usize, usize)> {
        self.pick_next_as(cpu, true)
    }
```

and inside `pick_next_as`:

`kernel/kernel64/src/sched.rs:1812-1817`
```rust
        let bound = match (may_stay && !from.idle, yielding) {
            (false, _) => ANYONE,
            (true, false) => self.bound(cpu, l),
            // Yielding: the end of its own level, whatever its deadline.
            (true, true) => key(level(l.priority), PLACE),
        };
```

Rust note: `match` on a **tuple** `(a, b)` checks both values at once. `_` matches anything. For a yielding thread the bound is "the end of its own level": any waiting thread in the same level or a more important one wins.

The host test `a_yielding_fair_thread_gives_way_whatever_its_deadline` (`sched.rs:3374-3403`) checks this. The self-test was also changed to wait for both threads before judging.

Entry 331 has two other parts that are not about scheduling: the `mnt` command, VMware devices with more than 32 messages, and test disks of 32768 blocks (`RUN_DISK_BLOCKS`); and a CPU that arrives late at boot (an ARRIVED state), plus a timer self-test that retries on a busy host.

### Why this way

From entry 331:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Yield under EEVDF | Bound by the end of the thread's level | The tick's bound (deadline): a yielding thread with the earliest deadline kept the CPU (`aaabbb`, a panic) |
| The thread's virtual time | Unchanged | Pushed forward: it would lose fair time for being polite |
| The self-test | Waits for both threads | Judging early: a busy host could make it fail |

### See it work

Every boot prints `[selftest] threads: two yielding threads ran as "ababab"` (or another interleaving, never `aaabbb` or `bbbaaa`). `schedbench yield` measures the cost (section 15).

### Read more

- [331 A yield gives the CPU away again](../docs/journal/331-sched-yield.md)

---

## 15. Measuring it: schedbench

### The idea

A scheduler change can make one thing faster and another slower. You only know by measuring the same things, the same way, every time. A **benchmark** program runs fixed experiments and prints numbers.

### An analogy

A car's test track: the same laps every time, timed, so that a change to the engine can be compared.

It stops being accurate in one way: a test track is the same every day. TheTaaJ's benchmark runs under QEMU on a development machine that is also doing other things, so its numbers vary, and the test only checks that each experiment ran, not how fast.

### How TheTaaJ does it

Entry 116 added `kernel/kernel64/scripts/schedbench.c`, a C program built with the ported C library, so it uses the same paths as any C program. It measures:

- **yield**: the cost of one `sched_yield`.
- **hand-off**: two threads passing a token back and forth.
- **create**: creating and joining a thread.
- **spawn**: starting and waiting for a program.
- **wake**: the time from waking a thread to its running.
- **scale**: the same work on 1, 2 and 4 threads.
- **fair**: several busy threads in one common time window; how much each got.
- **inherit**: the check of section 9.

`make schedbench64-test` boots the kernel three times, with 1, 2 and 4 CPUs, and in each runs `with programs schedbench all N`.

Entry 116's KVM numbers for 1/2/4 CPUs:

| Measure | 1 CPU | 2 CPUs | 4 CPUs |
|---|---|---|---|
| yield | 355 ns | 472 ns | 516 ns |
| hand-off | 872 ns | 8343 ns | 8654 ns |
| fair (per thread) | 493-499 ms | about 998 ms | about 1990 ms |

The lesson recorded: a wake-up across CPUs costs about ten times more than one on the same CPU. That lesson led to sections 6 and 13.

The first fairness run had a bug: each thread measured from its own start, so the results measured the start order (1175/897/718/717 ms), not fairness. The fix was a **common window**: all threads measure the same interval.

### Why this way

From entry 116:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Language | A C program on the ported path | A Rust test program: it would not test the C library's threads |
| CPU counts | Three boots: 1, 2 and 4 | One boot: SMP effects would be invisible |
| Fairness | A common window | Each thread's own start: measured the start order |
| What the test checks | That it ran and printed every measure | Thresholds: numbers vary with the host |

### See it work

```
make schedbench64-test
```

It needs clang. It takes about 54-61 s under KVM (entry 116). The script `kernel/kernel64/scripts/schedbench-test.sh` checks lines such as `schedbench: yield [0-9]+ ns each` and `inherit: a child of a program at nice 7 runs at nice 7`. It writes a summary to `build/schedbench64.log.summary` and ends with:

```
the threads and scheduling benchmark ran on 1, 2 and 4 CPUs; every measurement printed, every program ended cleanly
```

With more CPUs: `SCHEDBENCH_CPUS="8 12" make schedbench64-test` (entry 291).

### Read more

- [116 The threads and scheduling benchmark](../docs/journal/116-sched-bench.md)
- [291 K195 measured and closed; K191's several timers](../docs/journal/291-sched-2.md)

---

## 16. Stopping a job: SIGSTOP, SIGTSTP and SIGCONT

### The idea

**Job control** lets you pause a program and carry on with it later. Ctrl+Z sends SIGTSTP to the program in the foreground; unless it catches the signal, it **stops**: none of its threads runs again until it is sent SIGCONT. Its parent is told that it stopped, and later that it continued. SIGSTOP does the same, and cannot be caught, ignored or blocked.

### An analogy

A pause button on a music player. The song is still loaded, the place in it is kept; nothing plays until you press play again. Pulling the plug (SIGKILL) works whether it is paused or not.

It stops being accurate in one way: a paused player is still, but a stopped program's thread may be stopped halfway through a request to the kernel. It finishes that request first, and stops on its way back to the program.

### How TheTaaJ does it

The decision is made where every signal's is, in `exec::decide` (`kernel/kernel64/src/exec.rs:337`). It has a new answer, `Decision::Stop`, for a signal in `abi::signal::STOPPED_BY_DEFAULT` that the program neither catches, ignores nor blocks:

`kernel/kernel64/src/exec.rs:360-372`
```rust
pub fn decide(bit: u64, caught: u64, ignored: u64, held: u64, ignored_by_default: u64, stopping: u64) -> Decision {
    if ignored & bit != 0 {
        Decision::Nothing
    } else if (caught | held) & bit != 0 {
        Decision::Pending
    } else if stopping & bit != 0 {
        Decision::Stop
    } else if ignored_by_default & bit != 0 {
        Decision::Nothing
    } else {
        Decision::End
    }
}
```

The state of a stopped process is one atomic word, in `kernel64::job` (`kernel/kernel64/src/job.rs`): stopped or not, the signal that stopped it, and two bits of "news" - a stop and a continue nobody has been told of yet. `Job::stop` and `Job::resume` change it with a compare-and-swap, and `Job::take` hands each piece of news to exactly one waiter. Being pure, it is host-tested with real threads racing (`many_waiters_one_is_told`, `stops_and_continues_racing_leave_one_state_and_its_news`).

**Where a thread stops.** Every thread passes `signals::on_return` on its way back to the program - after a system call, a fault, or the timer's interrupt, so a thread computing in a loop passes it at the next tick. The debugger's stop is there already (`debug::checkpoint`); the job's is right after it:

`kernel/kernel64/src/signals.rs:111-113`
```rust
    while process::job_checkpoint() {
        crate::debug::checkpoint(frame);
    }
```

`job_checkpoint` (`process.rs:2495`) waits in the queue `JOB` while `exec::stays_stopped(job.stopped(), must_stop())` - the same rule as the debugger's (j57-4): **never held while the process must stop**, that is, while it is being killed or replaced by an exec. The wait holds no lock and reads only two atomics, so a held thread blocks nobody (a debugger, a kill, a `ps`). SIGCONT wakes `JOB`; a kill wakes every thread of the process (`stop_other_threads`) and sets `must_stop`, so the thread leaves and the return path ends it. Rust note: `while f() { g() }` runs `g` each time `f` returns true - here: held, then let go, then the debugger's checkpoint again, in case a debugger stopped it meanwhile.

**Who is told.** `PROCESS_WAIT_EVENTS` (call 91, `ipc::wait_events`, `ipc.rs:1189`) is `PROCESS_WAIT` that can also return a stop or a continue, as the options `abi::wait_events::STOPPED` and `CONTINUED` ask. A program uses `taaj::wait_events`; C's `waitpid` with WUNTRACED and WCONTINUED will use it too. The option `NOHANG` (POSIX's WNOHANG) never waits: with nothing to tell it returns TimedOut at once (`taaj::wait_events_now`), which is what a shell's SIGCHLD handler calls. The decision of one look - an end, else news, else nothing or a wait - is `job::look`, pure and host-tested.

**Never stopped.** keeper, init and every service init starts are **system processes**. The kernel starts keeper as one (`process::spawn_system`, marked before it runs), and keeper and init start theirs with `abi::SPAWN_SYSTEM`, which only a system process may give. For them the stop signals do nothing, as if ignored (`job::defaults`). A stopped file service or display would hang every program that asks it.

**Two choices.** A signal whose default ends a program (SIGINT, SIGTERM) ends a stopped one at once - POSIX would keep it until SIGCONT. So Ctrl+C always gets you out of a stopped job. And SIGCONT drops any stop signal still waiting, as a new stop drops a waiting SIGCONT (POSIX).

### Why this way

From the K45 kernel journal (`k45-kernel-1`):

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where a thread stops | On its way back to the program, beside the debugger's stop | Inside the kernel, wherever it is: it might hold a lock, and everyone waiting on that lock would stop too |
| The wait while stopped | No lock, two atomics | Under the process's lock: a kill or a debugger would wait for SIGCONT |
| A kill of a stopped process | Always ends it (`must_stop` releases the hold) | Kept stopped until SIGCONT: SIGKILL must always work |
| SIGSTOP to init or a service | Does nothing (ignored) | Refused with an error: a signal to a group would fail halfway |
| SIGINT to a stopped job | Ends it at once | Pending until SIGCONT (POSIX): a stopped foreground job would leave the shell stuck |
| Telling the parent | A new call, each event once | Changing `PROCESS_WAIT`: every program that waits would see events it never asked for |

### See it work

`jobcheck64-test` and `aarch64-jobcheck-test` (`kernel/kernel64/scripts/jobcheck-test.sh`, since k45-chld-1; before that `jobcheck` was run by hand) run `jobcheck` (`user/src/bin/jobcheck.rs`), which ends with `jobcheck: all passed`, then `chldstop` (`kernel/kernel64/scripts/chldstop.c`): a parent sent SIGCHLD at its child's stop and continue, none with `SIGNAL_NOCLDSTOP` (call 98, POSIX's SA_NOCLDSTOP), one at the end as always. It stops `forever for 300` and keeps it stopped for 5 seconds: had it run, it would have ended by itself with 0. Its end comes from SIGKILL instead. Host tests: `job::tests` (`sigkill_always_ends_a_stopped_process`, `sigcont_lets_every_held_thread_go`, `the_stop_signals_stop_unless_caught_ignored_or_the_process_is_a_systems`) and `exec::tests`.

### Read more

- [K45: holding a job stopped (k45-kernel-1)](../docs/journal/456-k45-kernel-1.md)
- [K45: NOHANG for the wait (k45-kernel-2)](../docs/journal/457-k45-kernel-2.md)
- [K45's first part: job specs, `fg`, Ctrl+Z sent (k45-prep-1)](../docs/journal/455-k45-prep-1.md)

---

## 17. CPUs offline and back

### The idea

A CPU can be taken out of service while the system runs and given back later. Linux calls it CPU hotplug. While a CPU is away it runs nothing, no thread waits in its queue, and its interrupts are handled elsewhere. When it is back, it takes threads as before.

### An analogy

A checkout lane that closes. The people in its line go to the other lanes. The customer being served is finished and walks on, to be served at another lane. No one is sent to the closed lane until its light is on again. A customer who may only use that one lane (a pinned thread) keeps it open: the manager must first tell them another lane will do.

### How TheTaaJ does it

The policy's half is in `kernel/kernel64/src/sched.rs` (`Scheduler::offline`, `bring_online`, `leave_cpu`, `keep_runnable`). Each CPU has an `offline` flag, set under the CPU's own lock.

1. **`offline` refuses** CPU 0, which keeps the time and wakes every CPU's sleepers. It also refuses a CPU some thread may run on alone (`Offline::Pinned`).
2. In one hold of the CPU's lock, it **sets the flag and empties the queue**. The threads taken out are queued again elsewhere.
3. It **asks the CPU to choose**. On an offline CPU `pick_next_as` always picks the idle thread, and puts the thread that was running in an online CPU's queue.
4. Offering (`offer_from`), placing (`home`) and pushing (`enqueue`) all **pass an offline CPU over**. `enqueue` looks at the flag again under the chosen queue's lock, so a CPU that went offline between the choice and the push gets nothing.
5. An affinity naming **only offline CPUs**, possible only in a race with `offline`, is widened to every CPU online, as Linux does.

The mechanism's half is `threads::cpu_offline` and `cpu_online`. They call the policy, wait for the CPU to idle, and call the architecture: on AArch64, `gic::cpu_leaving` and `gic::cpu_back` move the CPU's interrupts to the boot CPU and back (K79, Track C). An offline CPU sits in its idle loop with its ticks stopped. It is not yet powered off.

### Switched off, and on again (sched-25)

On AArch64 an offline CPU is then switched off by the firmware: PSCI's `CPU_OFF`. Only the CPU itself can ask that, so `cpu_offline` asks it to, and the CPU does it at its next look in the idle loop (`power_off_here`):

1. It checks that it runs only its idle thread.
2. It masks its interrupts, and switches off its timer and its side of the GIC.
3. It marks itself `Off` (`kernel64::hotplug`). From then on, nobody waits for an answer from it: the PC's TLB shootdowns use `to_ask`, which leaves such CPUs out.
4. It calls `CPU_OFF`. If the firmware refuses, everything is put back, the refusal is logged, and the CPU idles offline as before.

Bringing it back (`cpu_online`) asks `CPU_ON` again, with the same stack and number. The CPU then runs the whole start of a CPU again: vectors, the GIC's part for it, its timer and its software interrupts. Then it is its idle thread again, from the top of its stack. `ON_PENDING` and `ALREADY_ON` (its `CPU_OFF` not yet finished) are waited out; `AFFINITY_INFO` says when a CPU is really off.

### For programs: CPU_STATE and `cpus` (sched-26)

A program asks with call 90, `CPU_STATE(system, op, cpu)`.

- **`GET`** reads a CPU's state, and works on any system handle. The `cpus` program lists every CPU this way.
- **`OFF`** and **`ON`** need the system handle with the **power right** (`rights::POWER`).
  - That right is not in `rights::ALL`, and a copy of a handle can never add a right it lacks. So only a handle given it from the start has it: init's, which passes it on only as `system.power`, to the power service.
  - The shell does not get it. `cpus off 1` typed there is refused, and `cpus` says why.
- **Every request is checked whole first** (`hotplug::Cpus::check_offline`): CPU 0, the last CPU online, a CPU part way through a change, and a number out of range are refused with nothing changed.

### Trade-offs and what's left

- An offline PC CPU is not switched off. It still takes the interrupts routed to it, and hands any thread they make ready to an online CPU.
- Until the power service holds `system.power` (Track C's `idle-states-1`), no program can take a CPU offline.

The journals are `docs/journal/747-sched-24.md`, `748-sched-25.md` and `749-sched-26.md`.

## Summary

- A thread is saved registers plus a stack. The switch (`switch_context`) saves only the six callee-saved registers and RSP, because the calling convention makes the caller save the rest. A new thread starts through a faked stack and `thread_trampoline`.
- The policy (`sched.rs`) is pure Rust and host-tested (62 tests); the mechanism (`threads.rs`, `context.rs`) touches the hardware.
- A 100 Hz tick and a 20 ms slice give round-robin. The switch happens at the end of the interrupt, after the EOI.
- Waiting is "mark yourself waiting, then look", so no wake-up is lost. Waiters remove themselves from queues. Wakers point straight at a thread's record (`Arc<Rec>`).
- Four rules make SMP safe: load only after save (the `leaving` flag), mark then look, stay in a queue until you leave, gone only when no CPU is on you.
- Each CPU has its own queue and lock. A CPU takes the oldest most important thread from any queue. Lower-numbered locks are only tried, 64 times, to avoid deadlock.
- An idle CPU is told by a reschedule interrupt (vector 0xF0), claimed by a compare-and-swap promise. Idle CPUs other than CPU 0 stop their tick. Idle polling was tried and undone.
- Programs can have up to 64 threads (THREAD_CREATE). The thread pointer is loaded at each switch. `exit` from any thread ends the process; the first code wins.
- CPU time is counted exactly at every switch and tick.
- Nice runs from -20 to 19, passed as levels 0-39. A ceiling stops programs raising themselves. init sets service priorities. A child inherits the asker's nice, clamped.
- One-shot timers give nanosecond sleeps (1 ms sleeps take about 1.025 ms).
- Futexes use 64 locked buckets keyed by (pid, address). Requeue makes condition broadcasts wake one at a time.
- Priorities -20..-1 are real time, 0..18 fair (EEVDF with Linux's weights and groups), 19 background. Scheduling contexts give budgets; a server's time is charged to its client.
- A call lends the caller's priority to the server and wakes it on the caller's CPU (7-9 us per call on 2 CPUs).
- A yielding thread gives way to anyone in its level, whatever its deadline.
- `make schedbench64-test` measures yield, hand-off, create, spawn, wake, scale and fairness on 1, 2 and 4 CPUs.
- SIGSTOP (and SIGTSTP, SIGTTIN, SIGTTOU not caught) stops every thread of a process on its way back to the program, holding no lock; SIGCONT lets them go; a kill always ends it. keeper, init and the services are never stopped. `PROCESS_WAIT_EVENTS` tells a parent of each stop and continue, once.

## Glossary

- **Affinity**: the set of CPUs a thread may run on, as a bitmask.
- **Budget**: a capacity of CPU time per period (for example 2 ms per 10 ms).
- **Callee-saved register**: a register a called function must give back unchanged (RBX, RBP, R12-R15, RSP on x86_64).
- **Ceiling**: the most important priority a process may set for itself.
- **Class**: a group of priority levels with one rule: real time (FIFO), fair (EEVDF), background.
- **Context switch**: saving one thread's registers and loading another's.
- **EEVDF**: Earliest Eligible Virtual Deadline First; the fair scheduler Linux and TheTaaJ use.
- **EOI**: End Of Interrupt; telling the interrupt controller that an interrupt has been handled.
- **Futex**: a kernel wait queue keyed by a user memory address; sleep only if the word still holds a value.
- **Guard page**: an unmapped page below a stack, so an overflow faults.
- **Job control**: stopping a program (Ctrl+Z, SIGTSTP) and continuing it later (SIGCONT), in the foreground or the background.
- **Idle thread**: the thread a CPU runs when nothing else is ready; it halts.
- **IPI**: inter-processor interrupt; one CPU interrupting another.
- **Key**: a 64-bit number packing a level and a virtual time, so one comparison orders threads.
- **Lending**: running a server at its client's priority while it works for that client.
- **Lost wake-up**: a wake-up that comes between a check and the sleep, and so is missed.
- **Nice**: the Unix priority value, -20 (most important) to 19.
- **Preemption**: taking the CPU from a thread that did not give it up.
- **Priority inversion**: an important thread waiting for a less important one that cannot run.
- **Reap**: freeing an exited thread's stack and record, done by another thread.
- **Requeue**: moving futex waiters from one address to another without waking them.
- **Reschedule interrupt**: TheTaaJ's IPI (vector 0xF0) that tells a CPU to choose again.
- **Round-robin**: running ready threads in turn, each for a slice.
- **Run queue**: the list of threads ready to run, one per CPU in TheTaaJ.
- **Scheduling context**: a kernel object holding a budget, which threads run on.
- **System process**: keeper, init or a service init started (`abi::SPAWN_SYSTEM`); never stopped by job control.
- **Slice**: how long a thread runs before others get a turn (2 ticks, 20 ms).
- **SMP**: symmetric multiprocessing; several equal CPUs sharing memory.
- **Sync wake-up**: waking a server on the CPU of the client that will wait for it.
- **Thread**: a stream of execution with its own registers and stack.
- **Thread pointer**: a register (FS base on x86_64, TPIDR_EL0 on AArch64) pointing at a thread's private data.
- **Tick**: one periodic timer interrupt (every 10 ms).
- **Tickless idle**: stopping the periodic tick on an idle CPU.
- **TLB shootdown**: telling other CPUs to forget a page translation that changed.
- **Virtual time (vruntime)**: a thread's CPU time scaled by its weight; the fair class runs the thread furthest behind.
- **Wait queue**: the list of threads waiting for one event.
- **Waker**: a shared pointer to a thread's scheduling record, used to wake it.
- **Weight**: how much a nice value counts in the fair class (nice 0 is 1024).
- **Yield**: giving the CPU to another ready thread of the same or higher importance.
