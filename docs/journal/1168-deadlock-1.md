# A port dropped under its channel's lock: one CPU spinning on a lock it held (deadlock-1)

*Journal entry #1168 · kernel fix and a new test. Written on MaK-WSL/sched, 2026-12-21. On origin/main (cdb77dd16), TheKernel 9580f86. TheKernel: kernel64/src/ipc.rs (`Shared::tell_ports`), kernel64/scripts/portrace-test.sh (new). TheTaaJ: user/src/bin/portrace.rs (new), Makefile (`portrace64-test`, `aarch64-portrace-test`, both in TEST64_PARTS).*

## Why

An `aarch64-keys-test` boot on branch pty-1 (TCG, `-smp 4`, kernel 9580f86 = main's) stopped with `*** KERNEL HUNG: CPU 0 has had no timer interrupt for 49646 ms`, the machine otherwise idle. CPUs 0, 1 and 2 "did not answer" (AArch64 has no NMI); CPU 3 ran the watchdog. A hang with interrupts off in the kernel: no program can cause one on purpose, and none should be able to by accident.

## What changed

- **`Shared::tell_ports` (ipc.rs):** the ports to tell are gathered under the channel's `watches` lock - each upgraded from its `Weak` to an `Arc` with its key - and told (`Port::post`) and let go after the lock is released. Nothing is posted to, and no `Arc<Port>` dropped, while `watches` is held. The `Vec` is made only when a port is to be told (an empty `collect` does not allocate). Comments in `tell_ports` and on `Shared::watches` say why.
- **`portrace` (user/src/bin/portrace.rs) and portrace-test.sh:** a program that makes the race happen on purpose. One channel and four threads: a sender sending on one end as fast as it can, a receiver draining the other, and two binders that each, 20,000 times, make a port, bind the receiving end to it (READY) and the sending end (WRITABLE), and close it. Every send and every receive tells the ports; every close may land in a telling. The test boots four CPUs, runs `with programs portrace 20000`, and checks the program finishes (`portrace: 40000 ports closed, ...`, `portrace: done`), the shell still answers, and no `KERNEL PANIC`, `CPU EXCEPTION` or `KERNEL HUNG`.
- **Makefile:** `portrace64-test` and `aarch64-portrace-test`, after the racing-buffers fuzzer's two in TEST64_PARTS. About 20 s under KVM.

## Bugs

### 1. `tell_ports` dropped the last reference to a port under the channel's `watches`, and `Port::drop` took `watches` again

**Evidence.** QEMU's `info registers -a` of the hung boot (`~/.cache/pty1-hung/keys.log.stall`), resolved with llvm-addr2line against that build's kernel ELF:

| CPU | PC | X0 (the lock) | X30 (the caller) | PSTATE |
|---|---|---|---|---|
| 0 (logd) | `SpinLock::lock` (sync.rs:50) in `IrqLock::lock` (irqlock.rs:34) | `ffffc00000048e10` | `Shared::tell_ports`, ipc.rs:248 - just after `self.watches.lock()` | `3c5`: IRQs masked |
| 1 (auditd) | the same | `ffffc00000048e10` | `<Port as Drop>::drop`, ipc.rs:3256 - `end.shared.watches.lock()` | masked |
| 2 (fs) | the same | `ffffc00000048e10` | `port_bind`, ipc.rs:3331 - `end.shared.watches.lock()` | masked |
| 3 (serial) | `halt_forever` | - | `watchdog::hung` | - |

Three CPUs spin on one lock - one channel's `watches` - with interrupts masked. An `IrqLock` keeps interrupts off while held, so its holder cannot be preempted or asleep: it must be running on a CPU. CPU 3 is in the watchdog. CPUs 0 and 2 are at the top of their system calls' lock (nothing of theirs is held further up: `tell_ports` is entered with no `watches` held, and `port_bind` lets the old end's lock go before taking the new one's). So the holder is CPU 1, and CPU 1 is waiting for the lock it holds. The only code that runs `Port::drop` with a `watches` held is `tell_ports`'s loop: `watch.port.upgrade()` makes an `Arc<Port>`, `port.post(...)`, and the `Arc` is dropped at the end of the `if let` - still inside the loop, under `watches` (the disassembly: `tell_ports+0x170` calls `Arc<Port>::drop_slow` before the guard's drop at `+0x1e4`). CPU 1's callee-saved registers fit: X23 a heap address one `Watch` (0x20 bytes) past another, X24 = 1 and X25 = 14 - `retain`'s kept and old counts.

**Cause.** A channel's note of a port (`Watch`) holds it weakly: closing the port is meant to need nothing from the channel. To tell a port, `tell_ports` upgrades the `Weak` to an `Arc` for the moment. If the port's holder closes it in that moment (its handle's `Arc` dropped on another CPU), `tell_ports`'s `Arc` is the last one, and dropping it runs `Port::drop` on the telling CPU. `Port::drop` (ipc.rs:3251-3258) tidies the notes of every channel the port is bound to - `end.shared.watches.lock().retain(...)` - and the channel being told is one of them. The same spinlock, taken twice on one CPU, with interrupts off: that CPU spins for ever, and every CPU that touches the channel afterwards (a send, a receive, a bind) joins it. With a port bound to two channels the same code could also make a two-CPU cycle (telling A drops a port bound to B while telling B drops one bound to A).

**Reproduced.** `portrace` (above) closes ports as fast as two threads can while the channel they are bound to is told on every send and receive.

- x86_64, KVM, 4 CPUs, before the fix: **2 of 2 boots hung** at once, before the program could print its result. Boot 1: the NMI's backtrace on CPU 0, `IrqLock::lock` <- `port_bind+0x742`, and the test's `info registers -a`: all four CPUs at the same `IrqLock::lock+0x22`, RDI (the lock) `ffffc000000b5e10` on each. Boot 2: each CPU's frame chain walked through QEMU's monitor (`x /2gx` along RBP; KASLR slide 0x16000000) and resolved:
  - CPU 2: `syscall_entry` <- `dispatch` (`send`) <- `send_lending` (ipc.rs:617) <- **`tell_ports` (ipc.rs:256 - the `Arc<Port>` dropped in the loop)** <- `Arc<Port>::drop_slow` <- **`Port::drop` (ipc.rs:3256)** <- `IrqLock::lock` - the holder, waiting for itself;
  - CPU 3: `receive` <- `receive_serving` (ipc.rs:1104, `writable_now`) <- `tell_ports` (ipc.rs:247) <- the lock;
  - CPUs 0 and 1: `port_bind` (ipc.rs:3331) <- the lock (the two binders).
- AArch64, TCG, 4 CPUs, before the fix: **1 of 1 boot hung**. CPU 1 in `Port::drop` (ipc.rs:3256) and CPU 2 in `tell_ports` (ipc.rs:248) on `watches`; CPUs 0 and 3 in `port_create`/`port_of` on the program's handle table - held by CPU 1, the receiver: `receive_serving` holds the process's `handles` while it calls `writable_now` (ipc.rs:1102), so the self-deadlock there also stopped every thread of the program that touched a handle. The same PCs as the keys-test hang.

**Fix.** `tell_ports` gathers `(Arc<Port>, key)` under `watches`, releases it, then posts and drops. A `Port::drop` that runs there now runs with no `watches` held. This is the order the rest of the file already keeps: `close` drops the object "outside the table's lock: closing may wake and bury"; `Port::take` asks its channel "without the port's lock, which the channel's watches take after their own". Posting outside `watches` changes nothing a waiter can see: `post` queues a key only if it is still bound and armed, and `PORT_WAIT` checks a key's channel is ready before handing it out (`Port::take`), so a post that crosses an unbind or a re-bind is dropped or re-checked, as before.

**Proof.** After the fix, x86_64 KVM: `portrace64-test` **20 of 20 passed** (`portrace: 40000 ports closed, ~56,000 messages sent, as many received, 0 binds failed`, ~20 s each). AArch64 TCG: `aarch64-portrace-test` **5 of 5 passed**. The same kernel passed `aarch64-keys-test`, the test that hung (Tests).

## Tests

On origin/main (cdb77dd16) with TheKernel 9580f86 plus this change, MaK-WSL, each boot under the test lock:

- Kernel host tests (`cargo test --lib --target x86_64-unknown-linux-gnu` in kernel/kernel64): 719 passed, 3 ignored.
- `portrace64-test`, KVM: before 2 of 2 hung; after 20 of 20 passed.
- `aarch64-portrace-test`, TCG: before 1 of 1 hung; after 5 of 5 passed (`portrace: 40000 ports closed, ~52,000 messages sent, as many received, 0 binds failed`).
- `make smp64-test` passed (29 s), `make boot64-test` passed (692 s), `make race64-test` passed (14 s), `make aarch64-race-test` passed (18 s), `make aarch64-test` passed (184 s: `all passed`), `make aarch64-keys-test` passed (263 s) - the test that hung.
- `tools/journal-check.py`, `lanes-check.py`, `marker-check.py`, `ready-check.py` clean.

## What is still missing

- `receive_serving` calls `writable_now` (and so `tell_ports`, and now any `Port::drop` a telling ends in) with the receiving process's `handles` lock held (ipc.rs:1074-1102). It is no deadlock: neither `tell_ports` nor `Port::drop` takes a process's handle table. But it is longer under that lock than it needs to be, and every other thread of the program waits on it; telling after `drop(table)` would be the tidier order. Not changed here, to keep the fix to the cause.
- Which ports were closed in the keys-test hang is not known (the boot reset itself); any service that closes a port while another thread of the machine sends on a channel bound to it can hit it - more likely on more CPUs and under load.

## The goals

A kernel no program can stop: not by a crafted race, not by a service closing a port at the wrong microsecond. And a test that makes the race happen in seconds, every night, on both architectures.

## Testing note

ipc (ports), kernel:

- `make portrace64-test` and `make aarch64-portrace-test` (both in `make test64`): four CPUs; each says `portrace: 40000 ports closed, N messages sent, N received, 0 binds failed`, `portrace: done`, then `passed`. Before deadlock-1 the machine hung within seconds (all CPUs spinning in `IrqLock::lock` on one channel's `watches`).
- By hand: `with programs portrace 20000` on a 4-CPU machine prints the same, and the shell answers after it.
