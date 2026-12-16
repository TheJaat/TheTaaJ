# With no memory left, the program that took it ends (memory-manager-1: K86)

*Journal entry #829 · MaK-WSL, 2026-12-14. On `registry-hold-1`. Milestone 2 part A: the rest of K86, "which program to stop decided by a user-space manager, not the kernel".*

## Why

Entry 268 gave the kernel a reserve and a signal when memory runs low. When it was gone all the same, the kernel ended whichever program touched a new page next. That is chance: a program that has taken 3 GiB goes on while the file service, which needed one page more, is ended, and every program with it loses its files for a moment. A soak with faults (K214) that starves the machine is bound to meet it.

## What it is

```
a program touches a page, and no frame is left
   |  before: it is ended
   v
it waits in the kernel (5 s at most)  --->  memd's handle is ready
                                              |  who has what?   MEMORY_HOLDERS
                                              |  choose          servicefile::memory
   its page is there, it goes on  <-----------+  end that one    MEMORY_STOP
```

- **The kernel has the mechanism.** A fault that finds no frame, with a manager there, is tried again each tick. Three calls: `MEMORY_MANAGER` (92), `MEMORY_HOLDERS` (93), `MEMORY_STOP` (94).
- **`memd`, a new service, has the choice** (`servicefile/src/memory.rs`, host-tested):
  - never a service;
  - the program with the most memory;
  - but one that is asking for more now goes before a quiet one of up to twice its size;
  - of two alike, the one started last.
- **A service is known by the kernel's own mark** (`SPAWN_SYSTEM`, K45): keeper, init and every service have it, and no program can give itself or another the mark.
- **init tries again** when there is no memory to start a service that ended: every second, its hold kept. `service list` says `waiting-for-memory` meanwhile.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| When to end a program | When one waits for memory, and still does 0.05 s later | At the low-memory signal: programs that can give back a cache are told then, and most times that is enough |
| memd's authority | Its handle, which ends a program only while one waits for memory | A right to end any program at any time: more than it needs |
| memd's own memory | Used once at the start, so it asks for none later; the kernel never makes it wait | Memory kept apart for it in the kernel |
| No memd, or a memd that does nothing | As it was before: whoever asks is ended, after 5 s at most | Waiting without an end |

## Bugs

1. **`memd` ended five times at its start, and the machine went on without it.** Its first boot: `[memd] no manager's handle: InvalidHandle`. It asked with handle 0; a program's first handle is `startup_handle(0)`, which is 1. Fixed there. The boot showed the other half by itself: with no memd, whoever asks next is ended, as before.
2. **`aarch64-memmanager-test` passed without a boot.** It stood in the Makefile above the line that looks for QEMU's ARM machine (`HAVE_A64`), and `ifeq` is read where it stands: "not found ... not run", exit 0. Moved below it. No other test stands so (every `ifeq` of `HAVE_A64`, `HAVE_CC`, `HAVE_CLANG` looked at against where it is set).
3. **`memd` found no program to end.**
   - Evidence: the second boot, both CPUs: `[memd] no memory left, and no program to end for it`, every second, until the kernel ended the program by its old way after 5 s.
   - Cause: services were told from programs by how many starts each is from the kernel. init starts the shell's programs for it, so a program is as near as a service. Assumed, not looked up.
   - Fix: the kernel's mark for system processes, which was there already.
4. **A service could be gone for good for want of memory.**
   - Evidence: the same boot. `[init] fs has not answered for 4 s - stopping it`, then `could not restart fs: OutOfMemory`: the file service was given up on at its first failed start, and its clients' channels were let go.
   - Fix: "init tries again", above. Older than this branch, and seen only because memory stayed gone for seconds.
5. **An ended program's memory stayed taken for as long as somebody held its handle.** Older than this branch; nothing had shown it.
   - Evidence: `aarch64-memmanager-test`, third boot. Three programs ended one after the other, the quiet one of 40 MiB among them, and still no page for the shell for 5 s, until it was ended too. Its handles were two of the three's: background jobs, which it looks at when it is back at its prompt - where it could not get for want of a page.
   - Cause: the page tables and the pages went when the process's record did, at the last reference.
   - Fix: they go when its last thread is off every CPU (`thread_reaped`), as a record's that an exec replaced always did. What stays for the handle is the exit code and a few words.
   - And `memd` took the program for gone at its exit code, a moment before its pages were back, and chose the next: MEMORY_HOLDERS lists it now until they are.
   - Test: the third part holds two ended programs in the shell while a third must get 100 MiB. Before, it counted three ended, which depended on how quickly each started: on x86_64 the second found no room to start, so only two were.
6. **The test counted the kernel's own tests.** Its fourth boot did all it should, on both CPUs, and failed at "another program was ended": the programs the kernel ends on purpose while it starts ("memro", "port"). It looks from memd's start on now. The same two logs, checked again, pass.

## Results (2026-12-14, the fourth boot)

| | x86_64 (KVM) | AArch64 (emulated) |
|---|---|---|
| ended by memd | 5 of 5, with 82 to 160 MiB | 5 of 5, with 89 to 175 MiB |
| the quiet program | every byte kept; 2,071 rounds with the file service, none wrong | every byte kept; 1,334 rounds, none wrong |
| 100 MiB had again while the shell held the two ended | yes | yes |
| without memd | ended by the kernel, the machine went on | the same |

`bigmem64-test`, `swap64-test` and `boot64-test` passed with the same kernel.

## Not done

- **A system call that needs a page** for its answer (a read into memory never touched) still fails with `OutOfMemory`, as before: it may hold the kernel's locks, and cannot wait there. The same for starting a program.
- **The user is told in the log only**, not on the desktop.
- **A service that itself takes all the memory** is not ended by memd: it ends nobody then, and after 5 s the kernel's old way applies.

## Testing note

- Automated: `cd servicefile && cargo test memory`; `make memmanager64-test`, `make aarch64-memmanager-test` (256 MiB; memory taken five times, once by two programs together, while a quiet program keeps 40 MiB and uses the file service; then the same with memd stopped).
- By hand: `memuser grab`. The log says `[memd] no memory left: ... "memuser" ended`, and the shell goes on.
