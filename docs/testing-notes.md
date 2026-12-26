# Testing notes, collected

The testing note from the end of each journal entry, from entry 044 on, one after another, so that a run of steps can be tested in one sitting. Each is copied from its entry word for word; the entry has the story. For entries before 044, see the entry itself.

Build once and everything below runs from the root of TheTaaJ. `make run64` opens a QEMU window to type in; the kernel's log appears in the terminal it was started from. `make test64` runs every automated test and should end `test64: all passed`.

An ordinary boot runs only the quick self-tests (boot-11: `selftest=quick`). For a step that reads `[selftest]` lines, use `make run64 RUN_SELFTEST=full`, or press 2 as the machine starts.

---

## 044 · Waking the Other CPUs

[The entry](journal/044-waking-the-other-cpus.md)

```
make run64
```

Nothing new to type: what changed is in the kernel's log, in the terminal `make run64` was started from. Scroll up to just after the `[selftest] timer` line.

**In the log**

| Look for | You should see |
|---|---|
| `[acpi] 4 CPU(s)` | `[acpi] 4 CPU(s), APIC ids [0, 1, 2, 3]` |
| `[smp] CPU 1 awake` | Three lines, for CPU 1, 2 and 3, in that order, each with its APIC id and a different stack address |
| `[smp] 4 CPUs awake` | `[smp] 4 CPUs awake: CPU 0 runs everything; CPU 1, 2, 3 started through the page at 0x1000` |
| `[smp] counting together` | `4 CPUs reached 400000 of 400000 with a lock; without one NNNNNN, NNNN lost`. The first two numbers must be 400000. The last two differ on every boot; "0 lost" is possible but I have not seen it |

**In the window**

| Type | You should see |
|---|---|
| `primes`, or any command you like | Everything works as before: the system still runs on CPU 0 alone |

**Other numbers of CPUs**

| Run | You should see |
|---|---|
| `make run64 RUN_CPUS=1` | `[smp] 1 CPU: no others to start`, and a working system |
| `make run64 RUN_CPUS=2` | One `awake` line, `2 CPUs awake`, `reached 200000 of 200000 with a lock` |
| `make run64 RUN_CPUS=20` | `[smp] 4 more CPU(s) than the 16 this kernel uses: left asleep`, fifteen `awake` lines, `reached 1600000 of 1600000` *(slow to start in QEMU: twenty emulated CPUs on a few real ones)* |
| `make run64-uefi` | The same four lines as `make run64` |

**On the host**

```
cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu smp
```

should end `9 passed`.

```
make smp64-test
```

boots with 1, 2 and 20 CPUs and should end `smp64-test passed`.

Automated: `make test64`

---

## 045 · Each CPU Finds Itself: GS and `swapgs`

[The entry](journal/045-each-cpu-finds-itself.md)

```
make run64
```

Nothing new to type. In the kernel's log (the terminal `make run64` was started from):

| Look for | You should see |
|---|---|
| `[smp] CPU 1 awake` | The three `awake` lines as in entry 44, numbered 1, 2, 3 — each number now read by that CPU through its own GS |
| `[gs] system calls` | Twice: `[gs] system calls, timer interrupts, then a read through GS...`, each followed a few lines later by `[process] page fault at 0x… in user mode`, `user read at 0x5a5: page not present`, and `[process] N "gs" killed: page fault` |
| `[gs] FAILED` | Nothing. This line must not be there |
| `[selftest] user:` | `hello exited 42, spin and heapcheck exited 0, peek, cli, port, memro and gs were killed; 16 processes, nothing leaked` |

**In the window**

| Type | You should see |
|---|---|
| `primes`, `ps`, `cask` and a line, anything | Everything as before. Every key pressed is an interrupt and every command dozens of system calls, all through `swapgs` |

**Other numbers of CPUs**

| Run | You should see |
|---|---|
| `make run64 RUN_CPUS=1` | The same `[gs]` lines and a working system: GS is used with one CPU too |

Automated: `make test64`

---

## 046 · Threads on Every CPU

[The entry](journal/046-threads-on-every-cpu.md)

```
make run64
```

**In the log** (the terminal `make run64` was started from)

| Look for | You should see |
|---|---|
| `[selftest] threads: two yielding` | `ran as "ababab"` — still, because this runs before the other CPUs join |
| `[smp] 4 CPUs run threads` | `[smp] 4 CPUs run threads: each has its own timer and idle thread, and all take from one queue` |
| `[selftest] smp:` | `threads ran on all 4 CPUs at once; 40000 hand-offs between two threads, none lost; nothing leaked` |
| `FAILED` | Nothing |

Start it five or six times. Every start should get to the prompt: the bug of this entry showed as one start in three stopping after the `[smp] 4 CPUs run threads` line.

**In the window** — the system is now on four CPUs; it should behave exactly as before

| Type | You should see |
|---|---|
| `primes` | The primes, as before |
| `ps` | The process list. Run it a few times |
| `forever &` four times, then `jobs` | Four jobs running. With one CPU the shell would now feel slow; with four it should not: type `echo still quick` and see it at once |
| `kill 1`, `kill 2`, `kill 3`, `kill 4` | Each `forever` stopped *(spinning programs being killed from another CPU; the automated test kills one at a time)* |
| `cat welcome \| wc` if you have a file, or `ls \| wc` | A count: a pipeline's two programs may now run on two CPUs |
| `cask`, a name, numbers, Ctrl+D | As in entry 43 |

**Other numbers of CPUs**

| Run | You should see |
|---|---|
| `make run64 RUN_CPUS=1` | `[selftest] smp: 1 CPU; 40000 hand-offs between two threads, none lost; nothing leaked`, and a working system |
| `make run64 RUN_CPUS=2` | `[smp] 2 CPUs run threads…` and `threads ran on all 2 CPUs at once` |

**On the host**

```
cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu sched
```

should end `20 passed`.

Automated: `make test64`

---

## 047 · One CPU Taps Another on the Shoulder: the Reschedule Interrupt

[The entry](journal/047-one-cpu-taps-another.md)

```
make run64
```

**In the log** (the terminal `make run64` was started from)

| Look for | You should see |
|---|---|
| `[selftest] wake-ups:` | `a thread woken by a busy CPU ran on an idle one NNN us later (median of 40; slowest NNNN us; 40 interrupts between CPUs)`. The first number should be in the hundreds, sometimes a little over a thousand; 10 000 would be a whole tick. The last should be 40 or 41 |
| `FAILED` | Nothing |

**In the window** — nothing new to type; the system should feel the same or a little quicker

| Type | You should see |
|---|---|
| `ls \| wc` | A count, at once: the two programs of a pipeline hand every line to each other, and each hand-over used to be able to wait for a tick |
| `forever &` then `echo still quick` | The echo at once, with one CPU spinning |
| `kill 1` | The `forever` stopped |
| `primes`, `ps`, `cask` | As before |

**Other numbers of CPUs**

| Run | You should see |
|---|---|
| `make run64 RUN_CPUS=1` | `[selftest] wake-ups: 1 CPU, so nobody to tell`, and a working system |
| `make run64 RUN_CPUS=2` | The `wake-ups` line as with four |

**On the host**

```
cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu sched
```

should end `27 passed`.

Automated: `make test64`

---

## 048 · The Kernel Outgrows Its Megabyte

[The entry](journal/048-the-kernel-outgrows-its-megabyte.md)

```
make big64-test
```

It builds a second kernel (a minute the first time) and boots it twice. You should see, at the end:

| Look for | You should see |
|---|---|
| The last line | `big64-test passed` |

and in the two logs:

```
grep -a "big image\|ramdisk  " build/big64-bios.log build/big64-uefi.log
```

| Look for | You should see |
|---|---|
| `build/big64-bios.log` … `ramdisk` | `ramdisk        0x2000 bytes at 0x300000` — at 3 MiB, above the kernel |
| `build/big64-bios.log` … `big image` | `[test] big image: the kernel ends at 0x2c…, above 2 MiB; 768 KiB of it at 0x…-0x… is byte for byte what was built` |
| `build/big64-uefi.log` … `big image` | The same line (and `ramdisk        none`: the UEFI loader carries no ramdisk) |
| `FAILED` | Nothing |

**The ordinary system** — it is loaded by the changed loader too

```
make run64
```

| Type | You should see |
|---|---|
| nothing | The system starts as before, to the shell's prompt |
| `ls`, `primes`, `ps` | As before |

**To see the wall itself** (optional): in `kernel/kernel64/linker.ld` change `KERNEL_LOAD_LIMIT = 0x300000;` to `0x100000;` and run `make kernel64`. The build should stop with `the kernel image ends above 3 MiB, where the bootloader refuses to load it`. Change it back.

Automated: `make test64`

---

## 049 · The Milestone: A C Program on Four CPUs

[The entry](journal/049-the-milestone.md)

**1. Compile the C program on your machine and put it on the disk**

```
make cput C=cprimes
```

should end `cprimes is on build/taaj-disk.img: make run64, and type cprimes`.

**2. Run it, on four CPUs**

```
make run64
```

| Type | You should see |
|---|---|
| `cprimes 100` | `cprimes: 25 primes below 100` |
| `cprimes 12x` | `cprimes: not a limit between 0 and 1000000000: 12x` |
| `cprimes` | `usage: cprimes LIMIT` |
| `time cprimes 4000000` | `cprimes: 283146 primes below 4000000`, then `took 1.… s; the 4 CPUs worked for 1.… s in all` (mine: 1.05 and 1.08) — the two numbers about the same: one program, one CPU's work |
| `uptime` | `up … s (… ticks), on 4 CPUs` |
| `cprimes 60000000 &` and Enter, four times, quickly — each takes about a minute | `[1] cprimes 60000000` … `[4] cprimes 60000000` |
| `jobs` | Four jobs, running |
| `time wait` | Four lines `cprimes: 3562115 primes below 60000000`, then `took T s; the 4 CPUs worked for W s in all` with **W three to four times T** |

**3. The same on one CPU**

```
make run64 RUN_CPUS=1
```

| Type | You should see |
|---|---|
| `uptime` | `… on one CPU` |
| `cprimes 24000000 &` four times, then `time wait` | The same four answers (`1507122 primes below 24000000`), and `took T s; the one CPU worked for W s in all` with **W equal to T**, or a hair under. Typing will feel slow while they run - each key waits its turn behind four busy programs - so `time wait` may be read late and T may be much less than the minute the four really take. `uptime` before and after shows the real time. The ratio is the result. |

**4. Compare with your own machine** (optional)

```
build/c/host-cprimes 24000000
```

prints the line TheTaaJ printed. It is the same `libc/programs/cprimes.c`, compiled by `cc` against Linux's C library.

Automated: `make test64`

---

## 050 · First Words on AArch64

[The entry](journal/050-first-words-on-aarch64.md)

**1. Run the AArch64 kernel**

```
make run-aarch64
```

The serial port is your terminal. There is nothing to type yet. To leave QEMU: **Ctrl+A, then X**.

| Look for | Meaning |
|---|---|
| `Hello from TheTaaJ!` | the serial port works, through its mapping as a device |
| `kernel_main at 0xffffffff8008…` | Rust is running in the high half: the MMU is on |
| `[cpu] breakpoint at 0xffffffff8008… - continuing`, once | an exception was taken… |
| `[cpu] resumed after the breakpoint - exceptions round-trip` | …and returned from, with all 31 registers intact |
| `[cpu] Arm Cortex-A72 (id 0x410fd083), at exception level 1; the loader entered at level 1` | |
| `[cpu] 44 bits of physical address; MMU on, the kernel loaded at 0x40080000 and running at 0xffffffff80080000` | where it was put, and where it thinks it is |
| `[boot] device tree at 0x48000000: 1048576 bytes, version 17, boot CPU 0` | the loader's `x0` pointed at a real device tree |
| `[kernel] this is as far as the AArch64 port goes - halting` | the end, for now |

**2. Entered at exception level 2**

```
make run-aarch64 RUN_A64="-M virt,virtualization=on"
```

| Look for | Meaning |
|---|---|
| `…at exception level 1; the loader entered at level 2` | the kernel came down a level by itself |
| every other line as in step 1 | |

**3. A fault, caught**

```
make aarch64-test
qemu-system-aarch64 -M virt -cpu cortex-a72 -m 512M -nographic -kernel build/aarch64/Image-fault-page
```

The first command runs all the automated boots (it should end `aarch64-test: all passed`) and leaves the faulting kernel in `build/aarch64/`. The second runs it where you can watch.

| Look for | Meaning |
|---|---|
| `[test] forcing a page fault...` | |
| `*** CPU EXCEPTION 0x25: data abort` | the class, from the syndrome register |
| `kernel read at 0xffffffff00000000: not mapped (the level 1 table has no entry)` | who, what, where, and how far the table walk got |
| `from the kernel (vector 4), syndrome 0x96000005` | |
| a register dump, `pc` to `x30`, and then nothing | the kernel stopped |

**4. The PC is as it was**

```
make run64
```

| Type | You should see |
|---|---|
| `uptime` | `up … s (… ticks), on 4 CPUs` |
| `cprimes 100` | `cprimes: 25 primes below 100` |

**5. Host checks**

```
cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu aarch64
cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu devicetree
```

should end `test result: ok. 13 passed` and `test result: ok. 6 passed`.

Automated: `make test64`

---

## 051 · The Device Tree: A Machine Describes Itself

[The entry](journal/051-the-device-tree.md)

**1. The ordinary machine**

```
make run-aarch64
```

Nothing to type. To leave QEMU: **Ctrl+A, then X**.

| Look for | Meaning |
|---|---|
| `Hello from TheTaaJ!` and the `[cpu]` lines, as in entry 50 | the serial port now comes from the tree, and still works |
| `[tree] device tree at 0x48000000: 1048576 bytes, version 17, 56 nodes, the deepest 5 down` | the whole tree was walked |
| `[tree] machine     "linux,dummy-virt"` | QEMU's name for its machine |
| `[tree] memory      0x40000000 - 0x60000000 (512 MiB)` | |
| `[tree] cpus        1, with ids [0]` | |
| `[tree] serial      PL011 at 0x9000000, named as the console` | found through `/chosen` |
| `[tree]             its clock runs at 24000000 Hz` | found through a phandle |
| `[tree] interrupts  GIC version 2: shared part at 0x8000000, per-CPU part at 0x8010000` | |
| `[tree] timer       interrupts 29 (secure), 30 (physical), 27 (virtual), 26 (hypervisor)` | |
| `[tree] firmware    called with hvc` | |

**2. A different machine, the same kernel**

```
make run-aarch64 RUN_A64="-M virt,gic-version=3,virtualization=on -smp 4 -m 6G"
```

| Look for | Meaning |
|---|---|
| `…the loader entered at level 2` | |
| `[tree] memory      0x40000000 - 0x1c0000000 (6144 MiB)` | an end above 4 GiB |
| `[tree] cpus        4, with ids [0, 1, 2, 3]` | |
| `[tree] interrupts  GIC version 3: shared part at 0x8000000, per-CPU part at 0x80a0000` | |
| `[tree] firmware    called with smc` | |

**3. A tree with something missing**

```
make aarch64-test
make run-aarch64 RUN_A64="-dtb build/aarch64/clockless.dtb"
```

The first command runs every automated boot (it should end `aarch64-test: all passed`) and leaves the cut-down trees in `build/aarch64/`.

| Look for | Meaning |
|---|---|
| `[tree]             its clock is not given` | |
| `[tree] no serial port with a clock described: using the one QEMU's virt machine has, as a guess` | the fallback, saying that it is one |

and with `unnamed.dtb` in place of `clockless.dtb`: `[tree] serial      PL011 at 0x9000000, the first one found`.

**4. Host checks**

```
cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu devicetree
```

should end `test result: ok. 22 passed`. It takes a few seconds: one test reads eleven thousand damaged trees.

Automated: `make test64`

---

## 052 · Page Tables in Two Dialects

[The entry](journal/052-page-tables-in-two-dialects.md)

**1. The AArch64 kernel checks its page tables against the CPU**

```
make run-aarch64
```

Nothing to type. To leave QEMU: **Ctrl+A, then X**.

| Look for | Meaning |
|---|---|
| `[paging] the tables the CPU is using, read by the kernel: 5 lookups, all as the CPU does them` | the shared code reads AArch64 tables as the CPU does |
| `[paging] a page at 0x400b4000 mapped twice: written at 0xffffffffffe00000, read at 0xffffffffffe01000, where the CPU refuses a write` | what it writes means what was asked: one page, two addresses, two permissions |
| `[paging] a third address unmapped, then mapped to the page at 0x400b6000: the CPU reads the new page there` | unmapping, and making the CPU forget, work |
| `[kernel] this is as far as the AArch64 port goes - halting` | no panic on the way |

(The two page addresses may differ if the kernel's size changes.)

**2. Two rules broken on purpose**

```
make aarch64-test
qemu-system-aarch64 -M virt -cpu cortex-a72 -m 512M -nographic -kernel build/aarch64/Image-fault-rodata
qemu-system-aarch64 -M virt -cpu cortex-a72 -m 512M -nographic -kernel build/aarch64/Image-fault-nx
```

The first command should end `aarch64-test: all passed`, and leaves the two kernels in `build/aarch64/`.

| Kernel | Look for |
|---|---|
| `Image-fault-rodata` | `[test] writing to read-only data...` then `*** CPU EXCEPTION 0x25: data abort` and `kernel write at 0xffffffffffe01000: protection violation (at level 3)` |
| `Image-fault-nx` | `[test] executing data...` then `*** CPU EXCEPTION 0x21: instruction abort` and `kernel instruction fetch at 0xffffffffffe00000: protection violation (at level 3)` |

Each ends with a register dump and nothing after it.

**3. The PC, whose page tables the same code now writes**

```
make run64
```

| Type | You should see |
|---|---|
| `mem` | the memory summary, as before |
| `ps` | the list of processes - each one an address space made by the changed code |
| `cprimes 100` | `cprimes: 25 primes below 100` |

**4. Host checks**

```
cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu paging
```

should end `test result: ok. 20 passed`.

Automated: `make test64`

---

## 053 · One Memory Manager, Two CPUs

[The entry](journal/053-one-memory-manager-two-cpus.md)

**1. The AArch64 kernel starts its memory manager**

```
make run-aarch64
```

Nothing to type. To leave QEMU: **Ctrl+A, then X**.

| Look for | Meaning |
|---|---|
| `[memory] 130737 frames free of 393216 (510 MiB), bitmap 48 KiB at 0x40000000` | all of the 512 MiB found, less the kernel, the tree and the tables |
| `[memory] own page tables at 0x4000c000: direct map 0xffff800000000000, NX on, write protection on` | the switch happened - and the console survived it |
| `[memory] heap at 0xffffc00000000000, 1024 KiB to start` | `Box`, `Vec` and `String` now work |
| `[tree] read again through the direct map: the same 56 nodes, in memory kept out of the allocator` | the device tree is still readable, where it now is |
| `[selftest] top of memory: the highest free frame, at 0x5ffff000, written and read back` | the last page of memory is really there |
| `[selftest] protections: code RX, rodata R, data RW+NX, null and stack guard unmapped` | each part of the kernel has only the permissions it needs |
| `[selftest] memory: all passed` | the same line the PC prints |
| `[paging] the low half is off: address 0 and 0x40080d9c, where this code really is, translate to nothing` | a null pointer now faults |
| `[kernel] this is as far as the AArch64 port goes - halting` | no panic on the way |

(Frame counts and the small addresses may differ by a little if the kernel's size changes.)

**2. More memory than the kernel can reach at first**

```
make run-aarch64 RUN_A64="-m 6G"
```

| Look for | Meaning |
|---|---|
| `[tree] memory      0x40000000 - 0x1c0000000 (6144 MiB)` | six GiB described |
| `[memory] 1572480 frames free of 1835008 (6142 MiB), bitmap 224 KiB at 0x40000000` | all six in the allocator - five arrived in the second go |
| `[selftest] top of memory: the highest free frame, at 0x1bffff000, written and read back` | a page above 4 GiB, reached through the direct map |

**3. Four rules broken on purpose**

```
make aarch64-test
qemu-system-aarch64 -M virt -cpu cortex-a72 -m 512M -nographic -kernel build/aarch64/Image-fault-null
qemu-system-aarch64 -M virt -cpu cortex-a72 -m 512M -nographic -kernel build/aarch64/Image-fault-rodata
qemu-system-aarch64 -M virt -cpu cortex-a72 -m 512M -nographic -kernel build/aarch64/Image-fault-nx
```

The first command should end `aarch64-test: all passed`, and leaves the kernels in `build/aarch64/`. Leave each QEMU with **Ctrl+A, then X**.

| Kernel | Look for |
|---|---|
| `Image-fault-null` | `[test] reading through a null pointer...` then `*** CPU EXCEPTION 0x25: data abort` and `kernel read at 0x0: not mapped (the level 0 table has no entry)` |
| `Image-fault-rodata` | `[test] writing to read-only data...` then `kernel write at 0xffffffff800911a8: protection violation (at level 3)` |
| `Image-fault-nx` | `[test] executing data...` then `*** CPU EXCEPTION 0x21: instruction abort` and `kernel instruction fetch at 0xffffffff80094000: protection violation (at level 3)` |

The two addresses are now inside the kernel itself (`0xffffffff800…`), not a test page; their last digits may differ.

**4. A machine that keeps memory back**

`make aarch64-test` leaves `build/aarch64/reserved.dtb`, a device tree that reserves the first 64 KiB and the top 16 MiB:

```
make run-aarch64 RUN_A64="-dtb build/aarch64/reserved.dtb"
```

| Look for | Meaning |
|---|---|
| `[tree] reserved    0x40000000 - 0x40010000` and `[tree] reserved    0x5f000000 - 0x60000000` | both reservations read |
| `bitmap 48 KiB at 0x40010000` | the bitmap moved off the reserved 64 KiB |
| `(493 MiB)` in the `frames free` line | sixteen fewer than before |
| `the highest free frame, at 0x5efff000` | just below the reserved top |

**5. The PC, on the same memory manager**

```
make run64
```

In the terminal it was started from, before the prompt:

| Look for | Meaning |
|---|---|
| `[selftest] frames: allocate, free, reuse; the kernel's own are not free` | the new check, on the PC |
| `[selftest] top of memory: the highest free frame, at 0x…, written and read back` | the new check, on the PC |
| `[selftest] memory: all passed` | as before |

| Type | You should see |
|---|---|
| `mem` | the memory summary, as before |
| `ps` | the list of processes |
| `cprimes 100` | `cprimes: 25 primes below 100` |

**6. Host checks**

```
cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu
```

should end `test result: ok. 157 passed`.

Automated: `make test64`

---

## 054 · Interrupts and a Tick on AArch64

[The entry](journal/054-interrupts-and-a-tick-on-aarch64.md)

**1. The AArch64 kernel is interrupted by its timer**

```
make run-aarch64
```

Nothing to type. To leave QEMU: **Ctrl+A, then X**.

| Look for | Meaning |
|---|---|
| `[irq] GIC version 2: 288 interrupt lines, all off but the timer's` | the controller the device tree describes is set up |
| `[timer] the CPU's own: counts at 62500000 Hz, interrupt 27, 100 ticks a second` | the timer is started |
| `[selftest] timer: 10 ticks in 99 ms (expected 100)` | interrupts arrive, at the right rate (anything from 90 to about 130 is normal; more on a busy machine) |
| `[selftest] interrupts: 5 taken with a known value in each of 28 registers, none changed` | being interrupted loses nothing |
| `[selftest] interrupts masked for 35 ms: no tick arrived; unmasked: 3 counted at once` | masking works, and the time is not lost |
| `[kernel] this is as far as the AArch64 port goes - halting` | no panic on the way |

**2. The other version of the controller, and the other way in**

```
make run-aarch64 RUN_A64="-M virt,gic-version=3"
make run-aarch64 RUN_A64="-M virt,virtualization=on,gic-version=3"
```

| Look for | Meaning |
|---|---|
| `[irq] GIC version 3: 288 interrupt lines, all off but the timer's` | version 3 found and set up |
| the same three `[selftest]` lines | it interrupts just the same |
| in the second run: `the loader entered at level 2` | the kernel came down from level 2 and may still use the controller |

**3. A machine with no controller the kernel knows**

`make aarch64-test` leaves `build/aarch64/nogic.dtb`:

```
make aarch64-test
make run-aarch64 RUN_A64="-dtb build/aarch64/nogic.dtb"
```

The first command should end `aarch64-test: all passed`.

| Look for | Meaning |
|---|---|
| `[tree] interrupts  no controller that this kernel knows` | the tree was read, and has nothing usable |
| `[irq] the device tree describes no interrupt controller this kernel knows: no interrupts` | said plainly |
| no `[selftest] timer` line, then `[kernel] this is as far as the AArch64 port goes - halting` | the kernel did not wait for a tick that cannot come |

**4. The PC is unchanged**

```
make run64
```

| Type | You should see |
|---|---|
| `uptime` | the time since boot, counting up |
| `cprimes 100` | `cprimes: 25 primes below 100` |

**5. Host checks**

```
cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu gic
```

should end `test result: ok. 10 passed` (the nine new ones, and one device-tree test with "gic" in its name).

Automated: `make test64`

---

## 055 · Threads on AArch64

[The entry](journal/055-threads-on-aarch64.md)

**1. Threads on AArch64**

```
make run-aarch64
```

Nothing to type. To leave QEMU: **Ctrl+A, then X**.

| Look for | Meaning |
|---|---|
| `[selftest] timer: 10 ticks in 99 ms (expected 100)` | the shared timer test, now on this CPU too (98 to about 130 is normal) |
| `[selftest] context switch: there and back with a known value in each of 11 registers, none changed` | the switch keeps every register it must |
| `[selftest] threads: two yielding threads ran as "ababab"` | threads take turns |
| `[selftest] threads: a thread that never yields was preempted` | the tick takes the CPU back |
| `[selftest] threads: sleep(5) took 5 ticks; 200 threads spawned and reaped, nothing leaked` | sleeping works; stacks are recycled (5, 6 or 7 ticks) |
| `[kernel] this is as far as the AArch64 port goes - halting` | no panic on the way |

**2. Stacks that run out**

```
make aarch64-test
qemu-system-aarch64 -M virt -cpu cortex-a72 -m 512M -nographic -kernel build/aarch64/Image-fault-stack
qemu-system-aarch64 -M virt -cpu cortex-a72 -m 512M -nographic -kernel build/aarch64/Image-fault-thread-stack
```

The first command should end `aarch64-test: all passed` and leaves the kernels in `build/aarch64/`. Leave each QEMU with **Ctrl+A, then X**.

| Kernel | Look for |
|---|---|
| `Image-fault-stack` | `[test] overflowing the boot stack...` then `*** KERNEL STACK OVERFLOW: the boot stack ran out` and `kernel write at 0xffffffff800c0f90: the page kept unmapped below the stack` |
| `Image-fault-thread-stack` | `[test] overflowing a thread's stack...` then `*** KERNEL STACK OVERFLOW: a thread's stack ran out` and `kernel write at 0xffffd80000020e40: the page kept unmapped below the stack` |

Each is followed by a register dump and nothing after it. The addresses may differ in their middle digits; the last four are always below `1000` - the lowest page of a slot.

**3. The PC, with the shared tests**

```
make run64
```

In the terminal it was started from, before the prompt:

| Look for | Meaning |
|---|---|
| `[selftest] timer: 10 ticks in … ms (expected 100)` | as before, now timed through `arch::clock()` |
| `[selftest] threads: sleep(5) took … ticks; 200 threads spawned and reaped, nothing leaked` | as before |

| Type | You should see |
|---|---|
| `ps` | the list of processes |
| `uptime` | the time since boot |

**4. Host checks**

```
cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu sched
```

should end `test result: ok.` with no failures - the scheduler's policy, the same code both CPUs now run.

Automated: `make test64`

---

## 056 · Programs on AArch64

[The entry](journal/056-programs-on-aarch64.md)

**1. Programs on AArch64**

```
make run-aarch64
```

Nothing to type. To leave QEMU: **Ctrl+A, then X**.

| Look for | Meaning |
|---|---|
| `[hello] hello from user mode! I am process 1, running at exception level 0` | a program runs, and its system calls work |
| `[hello] the kernel refused all 5 bad pointers` | bad pointers are refused, not followed |
| `[process]   user read at 0xffffffff80100000: protection violation (at level 3)` then `"peek" killed: data abort in a program` | a program cannot read the kernel |
| `[process] … "cli" killed: trapped system register access` | a program cannot mask interrupts |
| `[process]   user write at 0x100000000000: protection violation (at level 3)` then `"memro" killed` | read-only means read-only |
| `[regs] at the start: 29 registers zero, the stack pointer a multiple of 16` | nothing of the kernel's leaks into a new program |
| `[regs] 26 registers and the stack pointer, through system calls and timer interrupts for 5 ticks: none changed` | a program gets its registers back |
| `[selftest] user: hello exited 42, spin, heapcheck and regs exited 0, peek, cli and memro were killed; 14 processes, nothing leaked` | all seven, twice, every frame returned |
| `[selftest] ipc: echo service and client - rights, transfer, backpressure, crash isolation; 0 channels left` | channels and handles between programs |
| `[selftest] files: fs and fscheck, twice - every check passed, 0 channels and no frames left` | the file service and its heap |
| `[selftest] kill: spinning, yielding, sleeping, waiting and not yet started - each stopped within 3 ticks; nothing leaked` | ending a program from outside |
| `[kernel] this is as far as the AArch64 port goes - halting` | no panic on the way |

The lines of different programs are interleaved - they run at once - and process numbers above 1 can differ.

**2. The same on other machines**

```
make run-aarch64 RUN_A64="-M virt,virtualization=on,gic-version=3"
make run-aarch64 RUN_A64="-cpu cortex-a53 -m 6G"
```

The same lines as in 1.

**3. The PC, with the tests from their new file**

```
make run64
```

In the terminal it was started from, before the prompt:

| Look for | Meaning |
|---|---|
| `[hello] hello from user mode! I am process 1, running in ring 3` | the same program, the other CPU's word for it |
| `[selftest] user: hello exited 42, spin and heapcheck exited 0, peek, cli, port, memro and gs were killed; 16 processes, nothing leaked` | unchanged |
| `[selftest] ipc: …`, `[selftest] files: …`, `[selftest] kill: …` | unchanged |

| Type | You should see |
|---|---|
| `run hello` | `[hello] hello from user mode! …` and `the kernel refused all 5 bad pointers` |
| `ps` | the list of processes |

**4. Host checks**

```
cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu elf
readelf -h user/target/aarch64-unknown-none-softfloat/release/hello | grep Machine
readelf -h user/target/x86_64-unknown-none/release/hello | grep Machine
```

The first should end `test result: ok.`; the other two (from the top directory, after `make user-aarch64 user64`) should say `AArch64` and `Advanced Micro Devices X86-64`.

Automated: `make test64`

---

## 057 · C on AArch64

[The entry](journal/057-c-on-aarch64.md)

**1. C programs on AArch64**

```
make run-aarch64
```

Nothing to type. To leave QEMU: **Ctrl+A, then X**. After the `[selftest] kill:` line:

| Look for | Meaning |
|---|---|
| `Hello from C`, `argc 3`, `argv[1] one`, `argv[2] two words` | a C program started, with its arguments |
| `7.0 / 2 * 4 = 14` | arithmetic with fractions, done without floating-point registers |
| `[process] … "chello" exited with code 3` | what `main` returned |
| `[process] … "chello" exited with code 4` | what was given to `exit()` |
| `strings: 28 checks, all passed` and `memory: 15 checks, all passed` | the library's string functions and `malloc` |
| `apple fig pear` | `cmem sort pear apple fig` |
| `printf: 42 -7 ff 0X2A [   hi] [hi   ] [00042] x 100%` | `printf` |
| `cprimes: 25 primes below 100` | a loop that only computes |
| `[selftest] c: 8 runs of 4 C programs, twice - each ended with the code its main returned; nothing leaked` | every exit code as expected, twice, nothing left behind |
| `[kernel] this is as far as the AArch64 port goes - halting` | no panic on the way |

Each program's lines appear twice (the test runs two rounds).

**2. The files themselves**

```
make cprogs-aarch64
readelf -h build/c-aarch64/chello | grep Machine
readelf -lW build/c-aarch64/chello | grep LOAD
ls -l build/c-aarch64/chello build/c/chello
```

`Machine` should be `AArch64`; the three `LOAD` lines should end in `0x1000` (4 KiB alignment); the two files should be of similar size (about 50 KB and 54 KB), not 111 KB.

**3. The PC, unchanged**

```
make run64
```

| Type | You should see |
|---|---|
| `chello one "two words"` | `Hello from C`, `argc 3`, `argv[1] one`, `argv[2] two words` |
| `chello float` | `7.0 / 2 * 4 = 14` |
| `cmem` | `strings: 28 checks, all passed` and `memory: 15 checks, all passed` |

**4. Host checks**

```
cd libc && cargo clippy --release --target aarch64-unknown-none-softfloat
cd libc && cargo clippy --release
```

Both should print no warnings.

Automated: `make test64`

---

## 058 · Devices without a bus

[The entry](journal/058-devices-without-a-bus.md)

**1. No devices: thirty-two empty places**

```
make run-aarch64
```

Nothing to type. To leave QEMU: **Ctrl+A, then X**.

| Look for | Meaning |
|---|---|
| `[virtio] 32 places at 0xa000000 - 0xa004000: 0 with a device, 32 empty` | every place the tree lists was looked at; none is occupied |

**2. A disk and a second device**

```
head -c 3145216 /dev/zero > /tmp/taaj-a64-disk.img
make run-aarch64 RUN_A64="-drive file=/tmp/taaj-a64-disk.img,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0 -device virtio-rng-device"
```

| Look for | Meaning |
|---|---|
| `[virtio] 0xa003e00: block device (legacy interface), 6143 sectors (3071 KiB), interrupt 79 (edge)` | the disk, in the last place, with its real size |
| `[virtio] 0xa003c00: source of random numbers (legacy interface), interrupt 78 (edge)` | the second device, one place down |
| `[virtio] 32 places at 0xa000000 - 0xa004000: 2 with a device, 30 empty` | the count |

**3. The newer interface**

```
make run-aarch64 RUN_A64="-global virtio-mmio.force-legacy=false -drive file=/tmp/taaj-a64-disk.img,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0"
```

| Look for | Meaning |
|---|---|
| `[virtio] 0xa003e00: block device (modern interface), 6143 sectors (3071 KiB), interrupt 79 (edge)` | the same disk, version 2 of the registers |

**4. What the tree itself says** (needs `dtc`: `sudo apt install device-tree-compiler`)

```
qemu-system-aarch64 -M virt -cpu cortex-a72 -machine dumpdtb=/tmp/virt.dtb
dtc -I dtb -O dts /tmp/virt.dtb | grep -c 'compatible = "virtio,mmio"'
```

should print `32`.

**5. Host checks**

```
cd virtio && cargo test
cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu devicetree
```

Both should end `test result: ok.` - 7 tests and 26 tests.

**6. The PC is unchanged**

```
make run64
```

| Type | You should see |
|---|---|
| `ls` | the files on the disk, as before |

Automated: `make test64`

---

## 059 · One driver, two machines

[The entry](journal/059-one-driver-two-machines.md)

**1. A disk, driven by a program**

```
python3 kernel/kernel64/scripts/disk-pattern.py make /tmp/taaj-a64-disk.img 6143
make run-aarch64 RUN_A64="-drive file=/tmp/taaj-a64-disk.img,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0"
```

Nothing to type. To leave QEMU: **Ctrl+A, then X**. Near the end:

| Look for | Meaning |
|---|---|
| `[virtio] 0xa003e00 block device: registers in the page at 0xa003000, 64 KiB DMA at 0x…, interrupt 79, off until its driver waits - ready for a driver` | the kernel made the three capabilities |
| `[blk] virtio disk at 0xa003e00: 6143 sectors (3071 KiB), queue of 1024, interrupts` | the driver, a program, set the device up |
| `[blkcheck] 348 checks, all passed: 6143 sectors, 33 written at 100 and the last one` (twice) | every request and refusal behaved |
| `[process] … "blk" exited with code 0` (twice) | the driver ended when its clients left |
| `[selftest] disk: blk and blkcheck, twice on one device - every check passed; 338 interrupts passed to the driver; nothing leaked` | interrupts were used; no memory or channel left behind (the number may differ a little) |

Then, after leaving QEMU, the disk itself:

```
python3 kernel/kernel64/scripts/disk-pattern.py check /tmp/taaj-a64-disk.img 6143 written
```

should print `the disk image, read from outside: 34 sectors written, 6109 as they were`.

**2. The other interrupt controller**

```
python3 kernel/kernel64/scripts/disk-pattern.py make /tmp/taaj-a64-disk.img 6143
make run-aarch64 RUN_A64="-M virt,gic-version=3 -drive file=/tmp/taaj-a64-disk.img,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0"
```

| Look for | Meaning |
|---|---|
| `[irq] GIC version 3: 288 interrupt lines, all off but the timer's` | version 3 |
| the same `[blk]`, `[blkcheck]` and `[selftest] disk:` lines as in 1 | the interrupt was routed there too |

**3. A read-only disk**

```
python3 kernel/kernel64/scripts/disk-pattern.py make /tmp/taaj-a64-disk.img 6143
make run-aarch64 RUN_A64="-drive file=/tmp/taaj-a64-disk.img,if=none,format=raw,id=d0,readonly=on -device virtio-blk-device,drive=d0"
python3 kernel/kernel64/scripts/disk-pattern.py check /tmp/taaj-a64-disk.img 6143 untouched
```

| Look for | Meaning |
|---|---|
| `[blk] virtio disk at 0xa003e00: 6143 sectors (3071 KiB), read-only, queue of 1024, interrupts` | the driver noticed |
| `[blkcheck] 340 checks, all passed: 6143 sectors, read-only - every write refused` | no write got through |
| `the disk image, read from outside: 0 sectors written, 6143 as they were` | and the file agrees |

**4. No disk, and a disk with no driver**

```
make run-aarch64
make run-aarch64 RUN_A64="-global virtio-mmio.force-legacy=false -drive file=/tmp/taaj-a64-disk.img,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0"
```

| Look for | Meaning |
|---|---|
| `[selftest] disk: no block device a driver exists for - not run` | both |
| `[virtio] 0xa003e00 block device: the modern interface - no driver speaks it yet` | the second only |

**5. Host checks**

```
cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu gic
cd kernel/abi && cargo test
cd virtio && cargo test
```

Each should end `test result: ok.` - 12, 7 and 8 tests.

**6. The PC's disk, through the same driver**

```
make run64
```

| Type | You should see |
|---|---|
| `ls` | the files on the disk, as before |
| `disk` | `disk: … sectors of 512 bytes (… KiB)`, as before |

Automated: `make test64`

---

## 060 · The same system on the other CPU

[The entry](journal/060-the-same-system-on-the-other-cpu.md)

**1. The system, on AArch64**

```
make run-aarch64
```

The terminal you started it from is the machine's keyboard and screen. To leave QEMU: **Ctrl+A, then X**. The first time, it makes a disk (`build/aarch64/taaj-disk.img`) that is kept between runs.

Near the end of the boot:

| Look for | Meaning |
|---|---|
| `[kernel] serial port at 0x9000000, interrupt 33 (level): handed to init, for a driver` | the kernel gave the port away |
| `[virtio] 0xa003e00 block device: handed to init` | and the disk |
| `[init] started: registry fs blk shell serial; supervising` | the same services as on the PC, with `serial` for `kbd` and `display` |
| `[serial] serial port ready: keys in, text out (driver in user mode, process …)` | the driver is a program |
| `Welcome to TheTaaJ. Type help for the commands.` and `taaj:/>` | the shell |

Lines beginning `[shell]`, `[init]`, `[registry]` between your commands are the log; on this machine it shares the terminal.

| Type | You should see |
|---|---|
| `cat welcome` | `Hello from the host` |
| `ls` | the programs on the disk, among them `cat`, `cprimes`, `chello`, and last `22 files, 768884 bytes` (the number of bytes may differ) |
| `chello` | `Hello from C` and `argc 1` - a C program, loaded from the disk |
| `echo one two \| wc` | `1 line, 2 words, 8 bytes` |
| `write note hello` | `note: 6 bytes` |
| `cat note` | `hello` |

Somewhere in the first few keys the log says `[serial] 8 interrupts taken: the port says when it has something`, once for each driver started.

**2. A program computing, and a terminal that still answers**

| Type | You should see |
|---|---|
| `forever &` | `forever: spin until stopped (Ctrl+C)` and `[1] forever` |
| `echo still here` | `still here`, at once - before this entry, nothing more ever appeared |
| `jobs` | `[1] running  forever` |
| `kill %1` | `[process] … "forever" stopped: killed by request` and `[1] stopped  forever` |
| `jobs` | `no jobs` |

**3. A driver that dies, and one that hangs**

| Type | You should see |
|---|---|
| **F12** | `[serial] F12: simulating a driver bug - reading address 0`, `[process] … "serial" killed: data abort in a program`, `[init] serial ended with code -1000 - restarting it`, and a new `[serial] serial port ready` |
| `echo again` | `again` - the new driver works |
| **F11** | `[serial] F11: simulating a driver bug - looping forever`; two seconds later `[init] serial has not answered for 2 s - stopping it`, `[init] serial ended with code -1001 - restarting it`, and a new `[serial] serial port ready` |
| `echo once more` | `once more` |

(If your terminal does not send F11/F12 as `ESC [ 2 3 ~` / `ESC [ 2 4 ~`, these do nothing.)

**4. A machine without a disk, and the other interrupt controller**

```
make run-aarch64 RUN_A64_DEVICES=
make run-aarch64 RUN_A64="-M virt,gic-version=3"
```

| Look for | Meaning |
|---|---|
| first: `[init] started: registry fs shell serial; supervising` and `[fs] no disk (…): files in memory only`; the shell starts, `echo hi` works, `ls` answers `unknown command: ls (try help)` | the system comes up without a disk; programs are files, and there are none |
| second: `[irq] GIC version 3: 288 interrupt lines, all off but the timer's`, and `ls` and `echo hi` work as in 1 | the other interrupt controller |

**5. Host checks**

```
cd input && cargo test serial
cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu devicetree
```

**6. The two AArch64 tests alone**

```
make user-aarch64 cprogs-aarch64 kernel-aarch64
make aarch64-test
make aarch64-keys-test
```

should end `aarch64-test passed` and `aarch64-keys-test passed`. The second types 231 lines and takes about four minutes; its logs are `build/aarch64/keys.log` and `build/aarch64/busy.log`.

Automated: `make test64`

---

## 061 · Every CPU, and a loader of my own

[The entry](journal/061-every-cpu-and-a-loader-of-my-own.md)

**1. Four CPUs on AArch64**

```
make run-aarch64
```

The terminal you started it from is the machine's keyboard and screen. To leave QEMU: **Ctrl+A, then X**. The machine now has four CPUs.

In the boot log:

| Look for | Meaning |
|---|---|
| `[cpu] … the loader entered at level 1, with the MMU off` | new: the kernel says what state its loader left |
| `[tree] firmware    called with hvc` | how this machine's firmware is asked |
| `[smp] CPU 1 awake: named 0x1, stack below 0x…` (and CPU 2, CPU 3) | each CPU says so itself, on its own stack |
| `[smp] 4 CPUs awake: CPU 1, 2, 3 started by the firmware (PSCI 1.1, asked by hvc)` | all started |
| `[smp] counting together: 4 CPUs reached 400000 of 400000 with a lock; without one …, … lost` | the lock works; without one, counts are lost (the lost number differs each time) |
| `[smp] 4 CPUs run threads: each has its own timer and idle thread, and all take from one queue` | the scheduler has them |
| `[selftest] smp: threads ran on all 4 CPUs at once; 40000 hand-offs between two threads, none lost; nothing leaked` | threads really ran everywhere |
| `[selftest] wake-ups: a thread woken by a busy CPU ran on an idle one … us later (median of 40; …; 41 interrupts between CPUs)` | one CPU interrupts another |

| Type | You should see |
|---|---|
| `cprimes 24000000 &` four times | `[1] cprimes 24000000` … `[4] cprimes 24000000` |
| `time wait` | four lines `cprimes: 1507122 primes below 24000000`, then `took … s; the 4 CPUs worked for … s in all` - the second number is three to four times the first (I saw `took 9.91 s; the 4 CPUs worked for 36.93 s in all`) |
| `chello one` | `Hello from C`, `argc 2`, `argv[1] one` - each on a line of its own. Log lines (`[process] … "chello" exited with code 0`, `[shell] ran "chello one"`) may come before, after or between them, but not inside one |

**2. Other machines**

```
make run-aarch64 RUN_A64="-smp 1"
make run-aarch64 RUN_A64="-M virt,gic-version=3 -smp 8"
make run-aarch64 RUN_A64="-M virt,virtualization=on"
make run-aarch64 RUN_A64="-smp 20"
```

| Look for | Meaning |
|---|---|
| first: `[smp] 1 CPU: no others to start` | one CPU still works |
| second: `[irq] GIC version 3: …` and `[smp] 8 CPUs awake: CPU 1, 2, 3, 4, 5, 6, 7 started by the firmware (PSCI 1.1, asked by hvc)` | the other interrupt controller, eight CPUs |
| third: `the loader entered at level 2, with the MMU off` and `… (PSCI 1.1, asked by smc)` | entered at level 2: the firmware is called the other way |
| fourth: `[smp] 4 more CPU(s) than the 16 this kernel uses: left asleep` and `[smp] 16 CPUs awake: …` | more CPUs than the kernel has room for |

(A later `-smp` wins over the `-smp 4` the Makefile gives.)

**3. Booted by UEFI firmware, through my loader**

```
make run-aarch64-uefi
```

The firmware prints first: `UEFI firmware (version …)`, then `BdsDxe: failed to load Boot0001 "UEFI Misc Device" … Not Found` (that is the system's own disk, which has nothing on it to boot), then `BdsDxe: starting Boot0002 "UEFI Non-Block Boot Device" …`. Then:

| Look for | Meaning |
|---|---|
| `TheTaaJBoot (UEFI, AArch64)` | my loader is running |
| `kernel … KiB at 0x…` | where it put the image |
| `device tree … bytes at 0x…, copied to 0x… with 3 ranges the firmware keeps` | the tree it found, and what it added |
| `firmware at exception level 1 - exiting boot services` | the last thing it can say |
| `Hello from TheTaaJ!` | the kernel |
| `[cpu] … the loader entered at level 1, with the MMU off` | the loader turned it off |
| three lines `[tree] reserved    0x… - 0x…` | the firmware's memory, read by the kernel out of the tree |
| the `[smp]` lines of 1, and then the shell | everything else is the same |

| Type | You should see |
|---|---|
| `cat welcome` | `Hello from the host` |
| `chello` | `Hello from C` and `argc 1` |

**4. Firmware that has no device tree**

```
make aarch64-esp
cp /usr/share/AAVMF/AAVMF_VARS.fd build/aarch64/vars.fd
qemu-system-aarch64 -M virt -cpu cortex-a72 -m 512M -nographic \
    -drive if=pflash,format=raw,readonly=on,file=/usr/share/AAVMF/AAVMF_CODE.fd \
    -drive if=pflash,format=raw,file=build/aarch64/vars.fd \
    -drive file=build/aarch64/esp.img,format=raw,if=none,id=esp -device virtio-blk-pci,drive=esp
```

(`-M virt` without `acpi=off`.) You should see `TheTaaJBoot: the firmware has no device tree to give (on QEMU: start the machine with -M virt,acpi=off) (status 0x800000000000000e)`, and no `Hello from TheTaaJ!`. After five seconds the firmware says `BdsDxe: failed to start Boot0001 … Not Found` and tries the network (`>>Start PXE over IPv4.`). Leave with Ctrl+A, then X.

**5. Lines kept whole, and not held for ever**

In `make run-aarch64`:

| Type | You should see |
|---|---|
| `chello fail` | `Hello from C`, `argc 2`, `argv[1] fail`, `chello exited with code 3` - each line whole; no `[process]` or `[shell]` text in the middle of one |
| `cprimes 100 > out &` then nothing | `[1] cprimes 100 > out`, a new prompt `taaj:/> `, and a moment later, on the prompt's line, `[process] … "cprimes" exited with code 0` - the kernel's message waited for the prompt's line to end, briefly, and then did not |
| Enter | `[1] done  cprimes 100 > out` |

**6. Host checks**

```
cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu psci
cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu logmerge
cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu gic
```

should say `5 passed`, `8 passed` and `13 passed`.

**7. The three AArch64 tests alone**

```
make user-aarch64 cprogs-aarch64 kernel-aarch64
make aarch64-test
make aarch64-keys-test
make aarch64-uefi-test
```

should end `aarch64-test: all passed`, `aarch64-keys-test passed` and `aarch64-uefi-test passed`. The UEFI test needs QEMU's firmware (`sudo apt install qemu-efi-aarch64`); without it the test says it was skipped.

Automated: `make test64`

---

## 062 · A network card

[The entry](journal/062-a-network-card.md)

**1. The card, on the PC**

```
make run64
```

`make run64` opens a QEMU window to type in; the kernel's log appears in the terminal it was started from. The machine now has a network card, on QEMU's own small network.

In the terminal's log:

| Look for | Meaning |
|---|---|
| `[pci] 00:04.0 virtio network card: ports 0x…, 160 KiB DMA at 0x…, MSI-X - handed to init` | the kernel found the card and gave it to init |
| `[init] started: registry display fs blk nic shell kbd; supervising` | `nic` is one of the services |
| `[nic] virtio network card at 00:04.0: address 52:54:00:12:34:56, link up, queues of 256 and 256, MSI-X interrupts` | the driver is running |

In the QEMU window:

| Type | You should see |
|---|---|
| `services` | `keys display init system files files.look disk.look nic` |
| `niccheck` | `[niccheck] nobody answers on this network: the card was asked to send one frame, and nothing more`, then `niccheck exited with code 77` - right: on this network nobody speaks the test's language |
| `niccheck now` | `usage: niccheck, niccheck restart` |

**2. A machine without a card**

```
make run64 RUN_NET=
```

| Look for / Type | You should see |
|---|---|
| in the log | no `[nic]` line; `[init] started: registry display fs blk shell kbd; supervising` |
| `niccheck` | `[niccheck] FAILED: no network card (or its driver stopped)` |

**3. With someone on the other end of the wire**

In one terminal, start the peer; it writes its two port numbers to a file:

```
kernel/kernel64/scripts/wire.py /tmp/wire.ports /tmp/wire.verdict &
cat /tmp/wire.ports
```

That prints two numbers, for example `46011 53872`. Put the first after `udp=127.0.0.1:` and the second after `localaddr=127.0.0.1:`:

```
make run64 RUN_NET="-netdev socket,id=n0,udp=127.0.0.1:46011,localaddr=127.0.0.1:53872 -device virtio-net-pci,netdev=n0"
```

| Type | You should see |
|---|---|
| `niccheck` | `[niccheck] 233 checks, all passed: card 52:54:00:12:34:56, 37 frames out, 176 in (101 passed on, 2 for others, 73 dropped)` (a few seconds; the log also shows `[nic] asked to stall: doing nothing for 50 ticks` and `[nic] working again` - that is check 9 keeping the driver busy) |
| `niccheck restart` | in the log: `[nic] asked to stall: doing nothing for 2000 ticks`, then after two seconds `[init] nic has not answered for 2 s - stopping it`, `[init] nic ended with code -1001 - restarting it`, a second `[nic] virtio network card at …` line, and `[niccheck] restart: 9 checks, all passed: the driver was stopped, another started, and the card works again` |

Close QEMU, then ask the peer what it saw:

```
kill %1; sleep 1; cat /tmp/wire.verdict
```

| Look for | Meaning |
|---|---|
| `wire: ok: 39 frames from 52:54:00:12:34:56: 34 to echo, 4 asking for a burst, 1 for frames to others` | every frame was at least 60 bytes, all from one address, none that should have been refused |

**4. The same on AArch64**

```
make run-aarch64
```

The terminal is the machine's keyboard and screen. To leave QEMU: **Ctrl+A, then X**.

| Look for | Meaning |
|---|---|
| `[virtio] 0xa003c00: network card (legacy interface), interrupt 78 (edge)` | found in the device tree's list of places |
| `[virtio] 0xa003c00 network card: handed to init` | given to init |
| `[nic] virtio network card at 0xa003c00: address 52:54:00:12:34:56, link up, queues of 1024 and 1024, interrupts` | the same driver, its registers in memory this time |

| Type | You should see |
|---|---|
| `niccheck` | `[niccheck] nobody answers on this network: …` and `niccheck exited with code 77` |

With the peer: start `wire.py` again as in step 3 (it was stopped there), and use the two numbers it writes this time:

```
make run-aarch64 RUN_A64="-netdev socket,id=n1,udp=127.0.0.1:46011,localaddr=127.0.0.1:53872 -device virtio-net-device,netdev=n1" RUN_A64_DEVICES="-drive file=build/aarch64/taaj-disk.img,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0"
```

| Type | You should see |
|---|---|
| `niccheck` | `[niccheck] 233 checks, all passed: card 52:54:00:12:34:56, 37 frames out, 176 in (101 passed on, 2 for others, 73 dropped)` |

**5. The tests by themselves**

```
make net64-test
make aarch64-net-test
```

Each ends with a `wire: ok: 39 frames from …` line and `net64-test passed` / `aarch64-net-test passed`. The logs are `build/net64.log` and `build/aarch64/net.log`; the peer's verdicts are beside them (`.wire`).

**6. Host checks**

```
cd kernel/abi && cargo test nic
cd virtio && cargo test
```

`8 passed` and `11 passed`.

Automated: `make test64`

---

## 063 · On the network

[The entry](journal/063-on-the-network.md)

**1. The machine on its network (PC)**

```
make run64
```

A QEMU window opens to type in; the kernel's log appears in the terminal.

In the terminal's log:

| Look for | Meaning |
|---|---|
| `[registry] net may ask for: nic` | the network service may use the card's driver, and nothing else |
| `[init] started: registry display fs blk nic net shell kbd; supervising` | `net` is a service |
| `[net] this machine is 10.0.2.15/24 on card 52:54:00:12:34:56, with its router at 10.0.2.2` | it is running |

| Type | You should see |
|---|---|
| `netinfo` | `address  10.0.2.15/24`, `router   10.0.2.2`, `card     52:54:00:12:34:56`, then four lines of counters, all 0 on a fresh boot |
| `ping 10.0.2.2` | four lines `56 bytes from 10.0.2.2: seq=1 ttl=255 time …` (seq 1 to 4, a second apart), then `4 sent to 10.0.2.2, 4 answered` |
| `ping 10.0.2.2 1 1000` | `1000 bytes from 10.0.2.2: seq=1 ttl=255 time …` |
| `ping 10.0.2.99 1` | after a second: `10.0.2.99 cannot be reached: seq=1, nobody on this network has that address`, `1 sent to 10.0.2.99, 0 answered`, `ping exited with code 1` |
| `ping` | `usage: ping ADDRESS [COUNT [BYTES]] - an address like 10.0.2.2, at most 1472 bytes` |
| `netinfo` | `frames` now counts some in and out |

(10.0.2.2 is QEMU's own router, inside the emulator. Please do not ping addresses outside 10.0.2.x in a test: QEMU would pass those on to the real network.)

**2. Datagrams between the machine and the host**

Start the machine with one of the host's ports passed on to the machine's port 7:

```
make run64 RUN_NET="-netdev user,id=n0,hostfwd=udp:127.0.0.1:5007-:7 -device virtio-net-pci,netdev=n0"
```

| Type (in QEMU) | You should see |
|---|---|
| `udpecho &` | `[1] udpecho`, and `udpecho: listening on port 7` |

Then in another terminal on the host:

```
echo hello | nc -u -w1 127.0.0.1 5007
```

| Look for | Meaning |
|---|---|
| `hello` printed by `nc` | the datagram went in, and its echo came back |
| in QEMU: `udpecho: 6 bytes from 10.0.2.2:…` | the machine saw it (6: `hello` and the newline) |

And the other way. On the host:

```
nc -u -l 127.0.0.1 5008
```

| Type (in QEMU) | You should see |
|---|---|
| `udpsend 10.0.2.2 5008 hello from taaj` | `udpsend: 15 bytes from port 49152 to 10.0.2.2:5008`, and on the host `nc` prints `hello from taaj`. Two seconds later the machine says `udpsend: no answer` (nobody typed one) |
| `udpecho 7 1` | `udpecho: port 7: another program has that port` |

**3. A machine without a card**

```
make run64 RUN_NET=
```

| Type | You should see |
|---|---|
| `ping 10.0.2.2 1` | `ping: no network (no card, or its service stopped)` |

**4. The same on AArch64**

```
make run-aarch64
```

The terminal is the keyboard and screen. To leave QEMU: **Ctrl+A, then X**.

| Look for | Meaning |
|---|---|
| `[net] this machine is 10.0.2.15/24 on card 52:54:00:12:34:56, with its router at 10.0.2.2` | the same service |

| Type | You should see |
|---|---|
| `ping 10.0.2.2 2` | two lines `56 bytes from 10.0.2.2: seq=… ttl=255 time …`, then `2 sent to 10.0.2.2, 2 answered` |
| `ping 10.0.2.99 1` | `10.0.2.99 cannot be reached: seq=1, nobody on this network has that address` |

**5. The tests by themselves**

```
make ip64-test
make aarch64-ip-test
```

Each prints a line from each of the two other sides, and ends `ip64-test passed` / `aarch64-ip-test passed`:

| Look for | Meaning |
|---|---|
| `wire: ok: 15 checks; … frames from 52:54:00:12:34:56; answered 0 questions for 10.0.2.2, 3 pings and 1 datagrams; … questions about addresses nobody has` | the router made by hand found nothing wrong |
| `host: ok: 5 checks; 1 datagrams from the machine answered` | over QEMU's network, datagrams got through both ways |

The logs are `build/ip64.log` (hand-made router) and `build/ip64.log.user` (QEMU's network), and the same under `build/aarch64/ip.log`.

**6. Host checks**

```
cd net && cargo test
cd kernel/abi && cargo test
```

`30 passed` and `21 passed`.

Automated: `make test64`

---

## 064 · Connections

[The entry](journal/064-connections.md)

**1. Connections out of the machine (PC)**

On the host, in one terminal, something to connect to - a listener that prints what it gets:

```
nc -l 127.0.0.1 5009
```

In another terminal:

```
make run64
```

| Type (in QEMU) | You should see |
|---|---|
| `tcpsend 10.0.2.2 5009 hello from taaj` | `tcpsend: connected to 10.0.2.2:5009 from port 49152`, `tcpsend: 16 bytes sent, sum 335d05b2`; on the host, `nc` prints `hello from taaj` and ends - this `nc` ends as soon as the other side says it has no more to send - so the machine reads to the end at once: `tcpsend: 0 bytes back, sum 00000000, in … ms` |
| `tcpsend 10.0.2.2 5009` | `tcpsend: 10.0.2.2:5009: nothing is listening on that port there` (the `nc` has ended), and `tcpsend exited with code 1` |
| `tcpsend 10.0.2.99 80` | after three seconds: `tcpsend: 10.0.2.99:80: nobody on this network has that address` |
| `netinfo` | a last line `tcp      … segments in, … sent again, 0 answered "no such connection"` |

**2. Connections into the machine, and C**

Start the machine with two of the host's ports passed on to the machine's ports 7 and 8000:

```
make run64 RUN_NET="-netdev user,id=n0,hostfwd=tcp:127.0.0.1:5007-:7,hostfwd=tcp:127.0.0.1:5080-:8000 -device virtio-net-pci,netdev=n0"
```

| Type (in QEMU) | You should see |
|---|---|
| `tcpecho &` | `[1] tcpecho`, and `tcpecho: listening on port 7` |

On the host:

```
echo hello there | nc -N 127.0.0.1 5007
```

| Look for | Meaning |
|---|---|
| `hello there` printed by `nc` | the line went in and came back |
| in QEMU: `tcpecho: 12 bytes echoed to 10.0.2.2:…` | the machine served the connection to its end |

| Type (in QEMU) | You should see |
|---|---|
| `cnet serve 7 1` | `cnet: port 7: another program has that port` |
| `cnet serve 8000 1` | `cnet: listening on port 8000`, and it waits |

On the host:

```
echo hi from the host | nc -N 127.0.0.1 5080
```

| Look for | Meaning |
|---|---|
| `you sent 17 bytes: HI FROM THE HOST` printed by `nc` | a C program accepted the connection, read to the end and answered |
| in QEMU: `cnet: 17 bytes from 10.0.2.2:…, answered` | |

And C going out. On the host: `nc -l 127.0.0.1 5009`, then:

| Type (in QEMU) | You should see |
|---|---|
| `cnet send 10.0.2.2 5009 hello from c` | `cnet: connected to 10.0.2.2:5009 from port …`; `nc` prints `hello from c` and ends; then `cnet: 0 bytes back, and the other side is done` |

**3. The same on AArch64**

On the host: `nc -l 127.0.0.1 5009`. Then:

```
make run-aarch64
```

The terminal is the keyboard and screen. To leave QEMU: **Ctrl+A, then X**.

| Type | You should see |
|---|---|
| `tcpsend 10.0.2.2 5009 hello from arm` | `tcpsend: connected to 10.0.2.2:5009 from port 49152`, `tcpsend: 15 bytes sent, sum …`; `nc` prints `hello from arm` and ends; `tcpsend: 0 bytes back, sum 00000000, in … ms` |
| `tcpsend 10.0.2.2 5009` | `tcpsend: 10.0.2.2:5009: nothing is listening on that port there` |

**4. The tests by themselves**

```
make tcp64-test
make aarch64-tcp-test
```

Each prints the host's verdict and ends `tcp64-test passed` / `aarch64-tcp-test passed`:

| Look for | Meaning |
|---|---|
| `host: ok: 5 checks; 3 connections from the machine served, 300029 bytes` | every connection into the machine came back whole, and the three out of it arrived |

Host checks:

```
cd net && cargo test           # 72 tests: the protocols, TCP and the stack
cd kernel/abi && cargo test    # 22 tests
make libc-test                 # errno, and inet.c against this machine's own
```

Automated: `make test64`

---

## 065 · A page from TheTaaJ

[The entry](journal/065-a-page-from-taaj.md)

**1. The page, from the PC**

Start the machine with the host's port 8080 passed on to the machine's port 80. (`make run64` puts the site on its disk as `www`, beside the programs.)

```
make run64 RUN_NET="-netdev user,id=n0,hostfwd=tcp:127.0.0.1:8080-:80 -device virtio-net-pci,netdev=n0"
```

| Type (in QEMU) | You should see |
|---|---|
| `httpd &` | `[1] httpd`, and `httpd: serving /www on port 80` |

On the host, in another terminal:

| Type (on the host) | You should see |
|---|---|
| `curl -i http://127.0.0.1:8080/` | `HTTP/1.1 200 OK`, `Server: TheTaaJ`, `Content-Type: text/html; charset=utf-8`, `Content-Length: 1974`, `Connection: close`, an empty line, and the page; in QEMU: `httpd: 10.0.2.2 "GET /" 200 1974 bytes` |
| `curl -s http://127.0.0.1:8080/ \| cmp - user/www/index.html && echo same` (in the TheTaaJ directory) | `same` |
| `curl -s http://127.0.0.1:8080/style.css \| cmp - user/www/style.css && echo same` | `same` |
| `curl -I http://127.0.0.1:8080/about/` | `HTTP/1.1 200 OK` and `Content-Length: 1549`, no page (HEAD); in QEMU: `"HEAD /about/" 200 0 bytes` |
| `curl -s -o /dev/null -w '%{http_code}\n' http://127.0.0.1:8080/nothing` | `404` |
| `curl --path-as-is -s -o /dev/null -w '%{http_code}\n' http://127.0.0.1:8080/../welcome` | `403`; in QEMU: `"GET /../welcome" 403 182 bytes` |
| `curl -i -X POST -d x=1 http://127.0.0.1:8080/` | `HTTP/1.1 405 Method Not Allowed` and `Allow: GET, HEAD` |
| `printf 'GET / HTTP/1.0\r\n\r\n' \| nc -N 127.0.0.1 8080 \| head -1` | `HTTP/1.1 200 OK` |

| Look for | Meaning |
|---|---|
| without `--path-as-is`, the `..` request is a `404`, and QEMU logs `"GET /welcome"` | curl removed the `..` itself before sending; the server never saw it |

And in a browser on the host: open `http://127.0.0.1:8080/`.

| Look for | Meaning |
|---|---|
| the page "TheTaaJ", in a serif font with a diagram in a grey box; "About this server" leads to a page with a table | the page and its style sheet both came from the machine |
| in QEMU: `"GET /" 200 1974 bytes` and `"GET /style.css" 200 1374 bytes` (a browser may also ask for `/favicon.ico`: `404`) | |

(I have not looked at the page in a browser myself: this row is what it should show.)

**2. The same on AArch64**

```
make run-aarch64 RUN_A64_DEVICES="-drive file=build/aarch64/taaj-disk.img,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0 -netdev user,id=n0,hostfwd=tcp:127.0.0.1:8080-:80 -device virtio-net-device,netdev=n0"
```

The terminal is the keyboard and screen. To leave QEMU: **Ctrl+A, then X**.

| Type | You should see |
|---|---|
| `httpd &` | `[1] httpd`, `httpd: serving /www on port 80` |

| Type (on the host, another terminal, in the TheTaaJ directory) | You should see |
|---|---|
| `curl -s http://127.0.0.1:8080/ \| head -5` | `<!doctype html>`, `<html lang="en">`, `<head>`, ... |
| `curl -s http://127.0.0.1:8080/ \| cmp - user/www/index.html && echo same` | `same`; in QEMU: `httpd: 10.0.2.2 "GET /" 200 1974 bytes` |

**3. The tests by themselves**

```
make http64-test
make aarch64-http-test
```

Each prints the host's verdict and ends `http64-test passed` / `aarch64-http-test passed`:

| Look for | Meaning |
|---|---|
| `host: ok: 17 checks` | every one of the nineteen connections was answered as it should be, the 1 MiB file byte for byte |

The machine's side is in `build/http64.log` (and `build/aarch64/http.log`): `grep -a 'httpd:' build/http64.log` shows one line per connection, ending with `httpd: 10.0.2.2 sent no request`.

Host checks:

```
cd net && cargo test           # 78 tests: the protocols, TCP, the stack and HTTP
```

Automated: `make test64`

---

## 066 · A screen and a pointer

[The entry](journal/066-a-screen-and-a-pointer.md)

**1. The PC: the arrow and clicks**

```
make run64
```

Click inside the QEMU window: QEMU then sends the host's mouse to the machine as a PS/2 mouse. **Ctrl+Alt+G** gives the mouse back to the host.

| Type / do | You should see |
|---|---|
| (at boot, in the terminal) | `[irq] PS/2 mouse on GSI 12, sharing the keyboard's vector` and `[kbd] PS/2 keyboard ready (driver in ring 3, process N); the mouse too` |
| move the mouse | a white arrow with a black outline moves on the screen |
| click left, right, middle | in the terminal: `[display] left button at (X, Y)`, `right …`, `middle …`, with where the arrow's tip was |
| move far past any edge | the arrow stops at the edge; a click there says `(0, …)`, `(1023, …)`, `(…, 0)` or `(…, 767)` |
| `echo hi` | `hi` on the screen; where the text is drawn under the arrow, the arrow stays on top and nothing is left behind when it moves away |

(I drove these with the monitor's `mouse_move` and `mouse_button`, not a hand on a mouse: these rows are what a real mouse should give.)

**2. AArch64: a screen, a keyboard and a tablet**

```
make run-aarch64-screen
```

QEMU opens a window; the kernel's log stays in the terminal. Close the window to leave.

| Type / do | You should see |
|---|---|
| (at boot, in the terminal) | `[screen] ramfb: 1024x768, 32 bits a pixel, 3072 KiB at …`, `[hid] virtio tablet at …: "QEMU Virtio Tablet"`, `[hid] virtio keyboard at …: "QEMU Virtio Keyboard"` |
| (in the window) | the amber band, the gradient, and the shell's prompt, as on the PC |
| `echo hi` (typed in the window) | `hi`, on the screen |
| move the host's mouse over the window | the arrow follows it with nothing to grab: the tablet sends where the host's pointer is |
| click near the window's top-left, then bottom-right corner | `[display] left button at (X, Y)` close to `(0, 0)`, then close to `(1023, 767)` |

`make run-aarch64` is unchanged: the serial terminal, no window.

(I started this without a window, `RUN_A64_DISPLAY="-display none"`, and saw the boot lines and the shell; the window rows are what it should show.)

**3. The tests by themselves**

```
make screen64-test
make aarch64-screen-test
```

| Look for | Meaning |
|---|---|
| `clicks: left (512, 384);right (612, 434);middle (1023, 767);left (783, 527)` (PC) | each click at the place worked out by hand, and the pointer stopped at the corner |
| `clicks: left (512, 384);right (612, 434);middle (511, 191);right (0, 0);left (1023, 767);left (783, 527)` (AArch64) | the mouse's steps and the tablet's jumps both moved the one pointer |
| `check-pointer: the arrow is at (783, 527), 114 pixels of it on the screen, and nowhere else` | the screenshot has the arrow where the pointer is, and none left behind |
| `screen64-test passed` / `aarch64-screen-test passed` | |

The screenshots are `build/screen64.log.ppm` and `build/aarch64/screen.log.ppm`, and they open in an image viewer.

Host checks:

```
cd gfx && cargo test           # 8 tests: clipping, copy, text, the arrow, save-under
cd input && cargo test         # 41 tests: keys, PS/2 packets, evdev events, virtio keys
cd virtio && cargo test        # 12 tests, the input device's configuration among them
cd kernel/abi && cargo test    # 23 tests, the POINTER message among them
```

Automated: `make test64`

---

## 067 · Windows

[The entry](journal/067-windows.md)

**1. The PC: windows**

```
make run64
```

Click inside the QEMU window so that it takes the mouse (**Ctrl+Alt+G** gives it back to the host).

| Type / do | You should see |
|---|---|
| (at boot) | the amber band, and below it a window with the title bar "terminal", grey-blue text on navy, the shell's prompt in it; in the terminal you started QEMU from: `[display] window 1 "terminal" opened, 984x632 at (19, 80)` |
| `counter &` | `[1] counter`; a small window "counter" opens over the terminal, at (200, 150), with an amber title bar and a red close box, `clicks: 0` and two buttons, `+1` and `quit`; the terminal's title bar turns grey-blue: the new window has the focus |
| click `+1` | the button looks pushed in while held; `clicks: 1` when let go |
| press on `+1`, move off it, let go | nothing counts |
| type `+` | `clicks: 2`: keys go to the window with the focus. In the log: `[counter] key +` |
| type `a` | nothing on the screen; in the log: `[counter] key a`, and the shell did not get it |
| click anywhere on the terminal | the terminal comes to the front and its title bar turns amber; counter's turns grey-blue (it is behind the terminal now) |
| `echo back` | `back`: the keys are the shell's again |
| drag the terminal by its title bar | the terminal follows the pointer; where it was, the desktop shows again. It stops with part of its title bar still on the screen, however far you drag. In the log, when you let go: `[display] window 1 moved to (x, y)` |
| click counter's title bar (drag the terminal aside first if it covers it) | counter comes to the front |
| click counter's close box | `[display] window 2: its program is asked to close it`, `[counter] closed by its close box`; the window goes, and the terminal has the focus again |
| `counter &`, then click `quit` | `[counter] quit`, and the window goes |

**2. AArch64: the same, in a window of QEMU's**

```
make run-aarch64-screen
```

The arrow follows the host's pointer over QEMU's window with nothing to grab (a tablet). Every row of 1 applies, from `counter &` on.

(I drove these through QEMU's monitor and QMP, as the automated tests do, and looked at the screenshots; not with a hand on a mouse in a window.)

**3. The tests by themselves**

```
make gui64-test
make aarch64-gui-test
```

| Look for | Meaning |
|---|---|
| `check-pixels: 3 pixels as expected` | the terminal is drawn where it was dragged, and the desktop where it and counter were |
| `check-pointer: the arrow is at (430, 162), 114 pixels of it on the screen, and nowhere else` | the arrow is on what was counter's close box |
| `gui64-test passed` / `aarch64-gui-test passed` | every step: the window opened, clicked, typed into, the focus given back, the terminal dragged, the window closed |

The log of one is the story of the test: `grep -a 'display\]\|counter\]\|shell\] line' build/gui64.log`.

Host checks:

```
cd gui && cargo test           # 22 tests: the protocol, the desktop's rules, the toolkit
cd gfx && cargo test           # 10 tests, Rect::union and Surface::region among them
```

Automated: `make test64`

---

## 068 · A text editor

[The entry](journal/068-text-editor.md)

**1. The PC: write a file**

```
make run64
```

| Type | You should see |
|---|---|
| `edit hello.md` | a window "edit hello.md" over the terminal, with a block cursor at the top left and a status line ` hello.md  line 1/1, column 1  a new file`; in the terminal you started QEMU from: `[edit] new file hello.md` |
| `# Hello`, Enter, `written on TheTaaJ` | the text as typed; the status line shows `line 2/2, column 19  [modified]` |
| Backspace a few times, then retype | characters go and come back; Backspace at the start of line 2 joins it onto line 1, Enter splits it again |
| the arrows, Home, End | the cursor moves; Up and Down from the end of a long line through a short one come back to the same column |
| click anywhere in the text | the cursor jumps there (or to the end of that line) |
| Ctrl+S | `saved, N bytes` in the status line, `[modified]` gone; in the log: `[edit] saved hello.md: N bytes, 2 lines` |
| type something, then Ctrl+Q | `unsaved changes: ctrl+q again to drop them` |
| Ctrl+Q | the window closes, and the shell has the keys again |
| `cat hello.md` | what was saved, without the last change |

**2. A long file: scrolling through a journal entry**

Put the previous entry on the disk first, with QEMU closed (the disk exists after the first `make run64`):

```
tools/tfstool-rs/target/release/tfstool put build/taaj-disk.img journal.md docs/journal/067-windows.md
make run64
```

| Type | You should see |
|---|---|
| `edit journal.md` | `# Windows` at the top; `[edit] opened journal.md: 325 lines, …`. Its dashes and arrows are drawn as `?`: the font has only ASCII |
| Page Down | the view moves 23 lines, and the old last line is now the first; `[edit] view from line 24` |
| hold Down | the view scrolls a line at a time once the cursor reaches the bottom |
| End on a line longer than 76 characters | the view scrolls sideways |
| the close box with unsaved changes | the status line warns; a second press closes |

**3. Write a journal entry, and copy it to the host**

```
make run64
```

In TheTaaJ: `edit entry.md`, write, Ctrl+S, Ctrl+Q. Close QEMU, then on the host:

```
tools/tfstool-rs/target/release/tfstool get build/taaj-disk.img entry.md > entry.md
```

`entry.md` holds exactly what was saved.

**4. AArch64**

```
make run-aarch64-screen
```

The same as 1 to 3, in QEMU's window, with `build/aarch64/taaj-disk.img` as the disk. It is the disk `make run-aarch64` uses, so close any other AArch64 QEMU first.

(I drove these through QEMU's monitor and QMP, as the automated tests do, and looked at a screenshot; not with my own hands on the keys.)

**5. The tests by themselves**

```
make edit64-test
make aarch64-edit-test
```

| Look for | Meaning |
|---|---|
| `check-pixels: 3 pixels as expected` | the cursor, the status line and the text drawn where they should be |
| `edit64-test passed` / `aarch64-edit-test passed` | every step of the three editing sessions, and the files on the disk exactly as typed, the unsaved changes not in them |

The editor's side of the story: `grep -a 'edit\]' build/edit64.log`. The files it saved, as read back: `build/edit64.log.note.got` and `build/edit64.log.long.got`.

Host checks:

```
cd gui && cargo test           # 38 tests, 16 of them the editor's (gui::text)
```

Automated: `make test64`

---

## 069 · A C compiler on TheTaaJ

[The entry](journal/069-tcc.md)

**1. The PC: compile a C program on TheTaaJ**

`make run64` now puts tcc, its headers and libc.a on the run disk. Put a C source on it first, with QEMU closed (the disk exists after the first `make run64`):

```
make run-disk
tools/tfstool-rs/target/release/tfstool put build/taaj-disk.img chello.c libc/programs/chello.c
make run64
```

| Type | You should see |
|---|---|
| `ls lib` | `libc.a` (about 208,000 bytes) and `tcc/` |
| `ls lib/tcc` | `include/` and `libtcc1.a` |
| `tcc chello.c -o mine` | nothing printed; in the log `[registry] shell gave tcc: files` and `"tcc" exited with code 0` |
| `mine one two` | `Hello from C`, `argc 3`, `argv[1] one`, `argv[2] two` |
| `mine float` | its lines, then `7.0 / 2 * 4 = 14` |
| `ls` | `mine`, a new file of about 110 KB |
| `write bad.c oops` | `bad.c: 5 bytes` (`oops` and a newline) |
| `tcc bad.c` | `bad.c:2: warning: type defaults to int`, `bad.c:2: error: ';' expected (got '<eof>')`, and `tcc exited with code 1` |

**2. Write a program in the editor and compile it**

```
make run64
```

| Type | You should see |
|---|---|
| `edit hi.c` | the editor's window |
| `#include <stdio.h>`, Enter, `int main(void) { printf("%.3f\n", 1.0 / 8); return 0; }`, Ctrl+S, Ctrl+Q | saved, and the shell again |
| `tcc hi.c -o hi` | nothing printed |
| `hi` | `0.125` |

**3. AArch64**

Close any AArch64 QEMU first: `build/aarch64/taaj-disk.img` is the disk `make run-aarch64` uses.

```
make run-aarch64-disk
tools/tfstool-rs/target/release/tfstool put build/aarch64/taaj-disk.img chello.c libc/programs/chello.c
make run-aarch64
```

The same as part 1, typed at the terminal; `ls lib` shows libc.a at about 239,000 bytes, and `mine` is about 125 KB.

**4. On the host**

```
make libc-test
build/tcc/x86_64/cross/taaj-tcc libc/programs/chello.c -o build/mine
```

| Look for | Meaning |
|---|---|
| `format: 2127 checks, all the same as the host's printf` | `%f %e %g` agree with glibc |
| `test result: ok. 3 passed` (third block) | strtod's helpers |
| `build/mine`, about 110 KB | the cross compiler: put it on a disk and it runs, the same file tcc on TheTaaJ writes |

**5. The tests by themselves**

```
make tcc64-test
make aarch64-tcc-test
make boot64-test
```

| Look for | Meaning |
|---|---|
| `tcc on TheTaaJ wrote hello, chello2, clib.o and clib2 byte for byte as tcc on the host does` | tcc ran on TheTaaJ, and its output is exactly right |
| `tcc64-test passed`, `aarch64-tcc-test passed` | all of it, on each machine |
| `library: 53 checks, all passed` in `build/serial64.log` | the new library parts, built by clang |
| `cfloat 1: 30000000 rounds, 0 wrong` (and 2, 3, 4) | four programs doing floating point at once, each keeping its own registers |

Automated: make test64

---

## 070 · TheTaaJ builds its C library and C programs

[The entry](journal/070-building-on-taaj.md)

**1. The PC: build the C library and the programs on TheTaaJ**

`make run64` puts tcc, the sources in `/src` and the script `/src/build` on the run disk.

```
make run64
```

| Type | You should see |
|---|---|
| `ls /src/libc/c` | the C library's `.c` files and `format.h` |
| `time source /src/build` | each command after a `+`, no errors, `built: the C library and 11 programs`, then `took` about 20 to 40 s |
| `ls ..` | the prompt is `taaj:/src/libc/programs>` now: the script's `cd` stays done. `libc.a` (about 225,000 bytes), `c/`, `programs/` |
| `./cprimes 100` | `cprimes: 25 primes below 100` |
| `./chello built here` | `Hello from C`, `argc 3`, `argv[1] built`, `argv[2] here` |
| `cd /` | the prompt is `taaj:/>` again |
| `write broken tcc nofile.c` | `broken: 13 bytes` |
| `source broken` | `+ tcc nofile.c`, `tcc: error: file 'nofile.c' not found`, `tcc exited with code 1`, `source: broken: stopped at line 1` |

**2. Change a program on TheTaaJ, and rebuild it there**

```
make run64
```

| Type | You should see |
|---|---|
| `edit /src/libc/programs/chello.c` | the editor, the file's first lines |
| Page Down twice, then Down seven times | the status line says `line 54/…`, on `print("Hello from C\n");` |
| End, Left five times, Backspace, `TheTaaJ` | the line now reads `print("Hello from TheTaaJ\n");` |
| Ctrl+S, Ctrl+Q | saved, and the shell again |
| `cd /src/libc/programs` | the prompt says `taaj:/src/libc/programs>` |
| `tcc -L.. chello.c -o chello` | nothing printed |
| `./chello` | `Hello from TheTaaJ` |
| `chello` | `Hello from C`: a bare name is always the program in `/`, wherever the shell is |

**3. AArch64**

Close any AArch64 QEMU first: `build/aarch64/taaj-disk.img` is the disk `make run-aarch64` uses.

```
make run-aarch64
```

The same as part 1, typed at the terminal. The build takes about 45 s, and this `libc.a` is about 276,000 bytes.

**4. The tests by themselves**

```
make tcc64-test
make aarch64-tcc-test
```

| Look for | Meaning |
|---|---|
| `took … s; the 2 CPUs worked for … s in all` in `build/tcc64.log` | how long the build took on TheTaaJ |
| `source: broken: stopped at line 3` in the log | a script stops at the command that fails |
| `tcc on TheTaaJ wrote all 28 files byte for byte as tcc on the host does: …` | everything built on TheTaaJ is exactly what the cross compiler builds |
| `tcc64-test passed`, `aarch64-tcc-test passed` | all of it, both boots, on each machine |

Automated: make test64

---

## 071 · TCC builds itself on TheTaaJ

[The entry](journal/071-tcc-builds-itself.md)

**1. The PC: TCC builds itself**

```
make run64
```

| Type | You should see |
|---|---|
| `ls /src/tcc` | `build`, `config.h`, `tcc.c`, `tccgen.c` and the rest: 24 files, `lib/`, about 1,277,000 bytes |
| `time source /src/tcc/build` | the six commands, each after a `+`, then `built: tcc by tcc, tcc by itself, and its library`, then `took` about 13 to 20 s |
| `ls ..` | the prompt is `taaj:/src/tcc/lib>`; `tcc2` and `tcc3` are both `502425` bytes: the same size, because they are the same file |
| `cd /` | the prompt is `taaj:/>` |

**2. Use the compiler TCC compiled, then put the old one back**

| Type | You should see |
|---|---|
| `mv tcc tcc.clang` | nothing printed: the compiler clang built is set aside |
| `cp src/tcc/tcc3 tcc` | `tcc: 502425 bytes` |
| `tcc src/libc/programs/cprimes.c -o p` | nothing printed, after a second or so |
| `p 1000` | `cprimes: 168 primes below 1000` |
| `rm tcc` | nothing printed |
| `mv tcc.clang tcc` | nothing printed: `/tcc` is the one from the host again |

**3. AArch64**

Close any AArch64 QEMU first: `build/aarch64/taaj-disk.img` is the disk `make run-aarch64` uses.

```
make run-aarch64
```

The same as parts 1 and 2, typed at the terminal. The build takes about 26 s. The sources are `arm64-*` instead of `x86_64-*` and `i386-*`, and tcc2 and tcc3 are both `598669` bytes.

**4. The tests by themselves**

```
make tcc64-test
make aarch64-tcc-test
```

| Look for | Meaning |
|---|---|
| `built: tcc by tcc, tcc by itself, and its library` in `build/tcc64.log` | all three generations were built on TheTaaJ |
| `tcc on TheTaaJ wrote all 38 files byte for byte as tcc on the host does: …` (36 on AArch64) | tcc2 and tcc3 are the same file and the cross compiler's, and libtcc1.a is the one TheTaaJ was given |
| `tcc64-test passed`, `aarch64-tcc-test passed` | all of it, on each machine |

Automated: make test64

---

## 072 · C++ on TheTaaJ

[The entry](journal/072-cxx-on-taaj.md)

**1. The PC: C++ programs**

```
make run64
```

The first `make run64` after this step builds `libc++.a` for the PC, which takes a few minutes.

| Type | You should see |
|---|---|
| `cxxhello pear apple pear fig` | `Hello from C++`, `4 words, 3 different, in order: apple fig pear pear`, `pear 2, apple 1, fig 1`, `the longest: apple (5 letters)` |
| `cxxhello` | `Hello from C++`, `give me some words: cxxhello pear apple pear fig` |
| `cxxhello antidisestablishmentarianism` | `1 word, 1 different, …`, `the longest: antidisestablishmentarianism (28 letters)`, then `caught: no word may be longer than 12 letters, and "antidisestablishmentarianism" is 28` |
| `cxxlib` | after a moment, `c++: 56 checks, all passed`, then `c++: the objects outside main were destroyed` |
| `cxxlib throw` | `libc++abi: terminating due to uncaught exception of type std::runtime_error: nobody catches this`, then `cxxlib exited with code 134` |

**2. The C library's new parts**

`clib` reads `welcome` and `docs/`, which the test disks have and the run disk does not; make them first (skip the first two lines if they are already there):

| Type | You should see |
|---|---|
| `mkdir docs` | nothing printed |
| `echo Hello from the host > welcome` | nothing printed |
| `with files clib` | `library: 70 checks, all passed`, then `library: atexit ran its handlers, newest first` |
| `ls` | `cxxhello` (about 427,000 bytes), `cxxlib` (about 751,000) and `clib` among the programs |

**3. AArch64**

Close any AArch64 QEMU first: `build/aarch64/taaj-disk.img` is the disk `make run-aarch64` uses.

```
make run-aarch64
```

The same as parts 1 and 2, typed at the terminal. `cxxhello` is about 410,000 bytes and `cxxlib` about 714,000.

**4. The tests by themselves**

```
make libc-test
make cxx64-test
make aarch64-cxx-test
```

| Look for | Meaning |
|---|---|
| `math: 150135396 checks against this machine's, 0 failed` | math.c gives glibc's answers, bit for bit |
| `scan: 200461 checks, all the same as the host's sscanf` | sscanf reads what glibc's does |
| `C++ on TheTaaJ (x86_64): cxxlib's 56 checks passed, the destructors ran after main, an uncaught exception ended in std::terminate, cxxhello sorted, counted and caught` | all of part 1 on the PC (`aarch64` for the other) |
| `cxx64-test passed`, `aarch64-cxx-test passed` | each machine |

Automated: make test64

---

## 073 · LLVM on TheTaaJ

[The entry](journal/073-llvm-on-taaj.md)

**1. The PC: llvm-tblgen**

```
make llvm-put
make run64
```

The first `make llvm-put` builds LLVM's Support and TableGen for the PC, about 230 files, which takes a few minutes. It puts `llvm-tblgen`, the 25 `.td` files it reads (under `src/llvm`) and a broken `bad.td` on the run disk. Close QEMU before running it.

| Type | You should see |
|---|---|
| `with readonly llvm-tblgen --version` | `TheTaaJ LLVM version 18.1.3`, `  Optimized build.` |
| `time with files llvm-tblgen -gen-vt -I src/llvm/include src/llvm/include/llvm/CodeGen/ValueTypes.td -o vt.inc` | `took` about 2 s |
| `time with files llvm-tblgen -gen-intrinsic-enums -I src/llvm/include src/llvm/include/llvm/IR/Intrinsics.td -o enums.inc` | `took` about 9 s |
| `with files llvm-tblgen bad.td` | `bad.td:2:17: error: Couldn't find class 'Nothing'`, the line `def something : Nothing;` with a `^` under `Nothing`, then `llvm-tblgen exited with code 1` |
| `ls` | `vt.inc` 18018, `enums.inc` 32736, `llvm-tblgen` 3634824, `bad.td` 38, and `src/` |

**2. The C library's new parts**

`clib` reads `welcome` and `docs/`. Make them first if they are not there yet:

| Type | You should see |
|---|---|
| `mkdir docs` | nothing printed |
| `echo Hello from the host > welcome` | nothing printed |
| `with files clib` | `library: 104 checks, all passed`, then `library: atexit ran its handlers, newest first` |
| `cxxlib` | `c++: 62 checks, all passed`, then `c++: the objects outside main were destroyed` |

**3. AArch64**

Close any AArch64 QEMU first.

```
make llvm-put-aarch64
make run-aarch64
```

The same as parts 1 and 2, typed at the terminal. Its disk already has `welcome`. The `-gen-vt` job takes about 3.5 s, and the intrinsics job about 19 s. `llvm-tblgen` is 3171856 bytes.

**4. The tests by themselves**

```
make libc-test
make llvm64-test
make aarch64-llvm-test
```

| Look for | Meaning |
|---|---|
| `llvm-tblgen on TheTaaJ (x86_64) read 25 .td files and wrote, byte for byte as the host's: vt.inc (18018 bytes) enums.inc (32736 bytes) impl.inc (3203861 bytes); took …` | all three jobs, and their outputs equal to the host's (`aarch64` for the other) |
| `llvm64-test passed`, `aarch64-llvm-test passed` | each machine |

Automated: make test64

---

## 074 · LLVM code generation on TheTaaJ

[The entry](journal/074-llvm-code-generation.md)

**1. The PC: llc and llvm-mc**

```
make llvm-put
make run64 RUN_DISK=build/llvm-disk.img
```

The first `make llvm-put` builds LLVM's code generators for the PC: about 1,500 files, which takes a long time. It makes a new 128 MiB run disk, `build/llvm-disk.img`, with everything the usual run disk has, plus:
- `llvm-tblgen`, `llc`, `llvm-mc`;
- `cwords.c` in LLVM's language for each machine (`x86_64.ll`, `aarch64.ll`) and in AArch64 assembly (`aarch64.s`);
- a broken `bad.ll` and `bad.s`.

Close QEMU before running it.

| Type | You should see |
|---|---|
| `with readonly llc --version` | `TheTaaJ LLVM version 18.1.3`, `Default target: x86_64-unknown-taaj`, and under `Registered Targets:` `aarch64`, `arm64`, `x86` and `x86-64` among others |
| `time with files llc -O2 x86_64.ll -o x86_64.s` | `took` about 6 s |
| `time with files llvm-mc -triple=x86_64-unknown-none-elf -filetype=obj x86_64.s -o x86_64.o` | `took` about 2 s |
| `time with files llc -O2 -filetype=obj aarch64.ll -o aarch64.o` | `took` about 7 s: AArch64 code, made on the PC |
| `with files llvm-mc -triple=aarch64-unknown-none-elf -filetype=obj aarch64.s -o mc-aarch64.o` | nothing printed |
| `with files llc bad.ll -o bad.out` | `program: error: program: bad.ll:2:7: error: value doesn't match function result type 'i32'`, the line `  ret i64 0` with a `^` under `i64`, then `llc exited with code 1` |
| `with files llvm-mc -triple=x86_64-unknown-none-elf -filetype=obj bad.s -o bad.o` | `bad.s:2:2: error: invalid instruction mnemonic 'notaninstruction'`, the line with `^~~~~~~~~~~~~~~~` under it, then `llvm-mc exited with code 1` |
| `ls` | `x86_64.s` 15906, `x86_64.o` 5848, `aarch64.o` 6712, `mc-aarch64.o` 6712, `llc` 34185400, `llvm-mc` 11067720 |

**2. The same files from the host's LLVM**

Close QEMU first. On the host:

```
tools/tfstool-rs/target/release/tfstool get build/llvm-disk.img aarch64.o > /tmp/taaj-aarch64.o
/usr/lib/llvm-18/bin/llc -O2 -filetype=obj build/llvm64.log.work/aarch64.ll -o /tmp/host-aarch64.o
cmp /tmp/taaj-aarch64.o /tmp/host-aarch64.o && echo same
```

| Look for | Meaning |
|---|---|
| `same` | the object TheTaaJ wrote is the host's, byte for byte (`build/llvm64.log.work` is there once `make llvm64-test` has run) |

**3. AArch64**

Close any AArch64 QEMU first.

```
make llvm-put-aarch64
make run-aarch64 RUN_A64_DISK=build/aarch64/llvm-disk.img
```

The same as part 1, typed at the terminal. `llc --version` says `Default target: aarch64-unknown-taaj`. The two `llc` steps take about 9 s each, and the `llvm-mc` steps about 3 s. `llc` is 28930096 bytes and `llvm-mc` 10395896. The four files it writes are the same sizes as on the PC, and the same bytes.

**4. The tests by themselves**

```
make libc-test
make llvm64-test
make aarch64-llvm-test
```

| Look for | Meaning |
|---|---|
| `libm: 45602992 checks against this machine's long double, 43614069 the nearest double, 0 too far off` | musl's functions on the host, against glibc's |
| `llc and llvm-mc on TheTaaJ (x86_64) wrote, byte for byte as the host's: x86_64.s (15906 bytes) aarch64.o (6712 bytes) x86_64.o (5848 bytes) mc-aarch64.o (6712 bytes)` | llc and llvm-mc's outputs equal to the host's (`aarch64` for the other machine) |
| `llvm64-test passed`, `aarch64-llvm-test passed` | each machine |

Automated: make test64

---

## 075 · Clang on TheTaaJ

[The entry](journal/075-clang-on-taaj.md)

**1. The PC: clang**

```
make llvm-put
make run64 RUN_DISK=build/llvm-disk.img
```

The first `make llvm-put` builds Clang for the PC: about 620 files more than E2, which takes a while. It makes a new 192 MiB run disk, `build/llvm-disk.img`, with what E2's had, plus:
- `clang`, its headers in `/lib/clang/18/include`, and the C library's headers in `/include`;
- TheTaaJ's C programs in `/src` (`src/cwords.c`, `src/chello.c`, ...);
- `cflags`: the options TheTaaJ's build compiles them with, as a response file;
- a broken `bad.c`.

Close QEMU before running it.

| Type | You should see |
|---|---|
| `with readonly clang --version` | `TheTaaJ clang version 18.1.3`, `Target: x86_64-unknown-taaj`, `Thread model: posix`, `InstalledDir: /` |
| `with readonly clang -print-resource-dir` | `/lib/clang/18` |
| `time with files clang @cflags -fno-ident -c src/cwords.c` | `took` about 20 s, nothing else printed |
| `time with files clang @cflags -c src/chello.c src/cmem.c src/cprint.c` | `took` about 35 s: three objects, from one clang |
| `with files clang @cflags -S src/chello.c -o chello.s` | nothing printed |
| `with files clang -c bad.c` | `bad.c:2:12: error: use of undeclared identifier 'x'`, the line `    2 \|     return x;` with a `^` under the `x`, `1 error generated.`, then `clang exited with code 1` |
| `with files clang -c nothere.c` | `clang: error: no such file or directory: 'nothere.c'`, `clang: error: no input files`, then `clang exited with code 1` |
| `ls` | `cwords.o` 5808, `chello.o` 2976, `cmem.o` 12864, `cprint.o` 2936, `chello.s` 7997, `clang` 82217968 (the last four were made without `-fno-ident`, so they carry `TheTaaJ clang version 18.1.3` in `.comment`) |

**2. The same object from the host's clang**

Close QEMU first. On the host:

```
tools/tfstool-rs/target/release/tfstool get build/llvm-disk.img cwords.o > /tmp/taaj-cwords.o
mkdir -p /tmp/e3/src && cp libc/programs/cwords.c /tmp/e3/src/
cd /tmp/e3
clang-18 --target=x86_64-unknown-none-elf -std=c11 -O2 -Wall -Wextra -Werror -ffreestanding \
    -fno-stack-protector -fno-pic -mno-red-zone -nostdlibinc -isystem ~/Workspace/TheTaaJ/libc/include \
    -fno-ident -c src/cwords.c -o /tmp/host-cwords.o
cmp /tmp/taaj-cwords.o /tmp/host-cwords.o && echo same
cd -
```

The host compiles from `src/cwords.c` too, in a directory of its own: an object holds the name of the file it was compiled from.

| Look for | Meaning |
|---|---|
| `same` | the object TheTaaJ wrote is the host's, byte for byte |

**3. AArch64**

Close any AArch64 QEMU first.

```
make llvm-put-aarch64
make run-aarch64 RUN_A64_DISK=build/aarch64/llvm-disk.img
```

The same as part 1, typed at the terminal. `clang --version` says `Target: aarch64-unknown-taaj`. The `cwords.c` step takes about 40 s and the three-file step about 55 s. `clang` is 67332776 bytes, `cwords.o` (with `-fno-ident`) 6648, `chello.o` 3336, `cmem.o` 13720, `cprint.o` 3432.

**4. The tests by themselves**

```
make clang64-test
make aarch64-clang-test
make llvm64-test
```

| Look for | Meaning |
|---|---|
| `clang on TheTaaJ (x86_64) wrote, byte for byte as the host's: chello.o cmem.o cprint.o cfile.o cstdio.o cwords.o cask.o cprimes.o cnet.o cfloat.o clib.o other.o cwords.s cstdio.i` | every output equal to the host's (`aarch64` for the other machine) |
| `clang's headers not on the disk (names over 27 bytes): avx512vlvp2intersectintrin.h ...` | the ten headers TaajFS cannot name yet |
| `clang64-test passed`, `aarch64-clang-test passed`, `llvm64-test passed` | each machine; llvm64-test now checks `llc: error: llc: bad.ll` |

Automated: make test64

---

## 076 · lld on TheTaaJ: TheTaaJ builds its C programs

[The entry](journal/076-lld-on-taaj.md)

**1. The PC: compile, link, run**

```
make llvm-put
make run64 RUN_DISK=build/llvm-disk.img
```

`make llvm-put` now makes a 256 MiB disk with E3's files and `ld.lld`, `lib/libc.a`, `user.ld` and `ldflags` (the build's linker options); the C programs are in `libc/programs`. Close QEMU before running it.

| Type | You should see |
|---|---|
| `with readonly ld.lld --version` | `TheTaaJ LLD 18.1.3 (compatible with GNU linkers)` |
| `time with files clang @cflags -c libc/programs/chello.c` | `took` about 17 s |
| `time with files ld.lld @ldflags chello.o lib/libc.a -o chello2` | `took` about 8 s (once 30 s: see "What is still missing"), nothing else printed |
| `chello2 one two` | `Hello from C`, `argc 3`, `argv[1] one`, `argv[2] two`, then the lines `chello` always prints |
| `with files ld.lld chello.o -o x` | `ld.lld: error: undefined symbol: write` (and others), each with `>>> referenced by chello.c`, then `ld.lld exited with code 1` |
| `ls` | `chello2` 62456, the same as `chello` |

**2. The same program as the build's**

Close QEMU first. On the host:

```
tools/tfstool-rs/target/release/tfstool get build/llvm-disk.img chello2 > /tmp/chello2
cmp /tmp/chello2 build/c/chello && echo same
```

| Look for | Meaning |
|---|---|
| `same` | the program TheTaaJ compiled and linked is the one the build made |

**3. AArch64**

```
make llvm-put-aarch64
make run-aarch64 RUN_A64_DISK=build/aarch64/llvm-disk.img
```

The same as part 1, but slow: the `clang` step takes about 30 s and the `ld.lld` step a minute or more (see "What is still missing"). `chello2` is 66568 bytes. Compare with `build/c-aarch64/chello`.

**4. The tests by themselves**

```
make clang64-test
make aarch64-clang-test
```

| Look for | Meaning |
|---|---|
| `ld.lld on TheTaaJ (x86_64) linked, byte for byte as the build's own programs: chello cmem cprint cfile cstdio cwords cask cprimes cnet cfloat clib` | all eleven programs equal to the build's (`aarch64` likewise) |
| `clang64-test passed`, `aarch64-clang-test passed` | each machine |

Automated: make test64

---

## 077 · A program starts a program: `clang x.c -o x` on TheTaaJ

[The entry](journal/077-a-program-starts-a-program.md)

**1. The PC: compile and link in one**

```
make llvm-put
make run64 RUN_DISK=build/llvm-disk.img
```

`make llvm-put` now also puts `/tmp` and `/lflags` on the disk, and makes the disk again if it is one from before E4 (smaller than 256 MiB). Close QEMU before running it.

| Type | You should see |
|---|---|
| `time with programs clang @cflags @lflags libc/programs/chello.c lib/libc.a -o chello3` | `[init] started /ld.lld for a program, from a file`, then `took` about 48 s, no errors |
| `chello3 one two` | `Hello from C`, `argc 3`, `argv[1] one`, `argv[2] two` |
| `with files clang @cflags @lflags libc/programs/chello.c lib/libc.a -o x` | `clang: error: unable to execute command: posix_spawn failed: not permitted`, `clang exited with code 1` |
| `with programs clang @cflags -nostdlib libc/programs/cwords.c -o y` | ld.lld's `undefined symbol` errors, then `clang: error: ld.lld command failed with exit code 1` |
| `ls tmp` | `empty`: clang removed the objects |

**2. The same program as the build's**

Close QEMU first. On the host:

```
tools/tfstool-rs/target/release/tfstool get build/llvm-disk.img chello3 > /tmp/chello3
cmp /tmp/chello3 build/c/chello && echo same
```

| Look for | Meaning |
|---|---|
| `same` | clang on TheTaaJ, starting ld.lld itself, made the build's program |

**3. AArch64**

```
make llvm-put-aarch64
make run-aarch64 RUN_A64_DISK=build/aarch64/llvm-disk.img
```

The same as part 1; the first step takes about 80 s. Compare with `build/c-aarch64/chello`.

**4. The tests by themselves**

```
make clang64-test
make aarch64-clang-test
```

| Look for | Meaning |
|---|---|
| `clang on TheTaaJ (x86_64) compiled and linked chello in one, starting ld.lld itself: the build's chello, byte for byte` | the one-step build, compared (`aarch64` likewise) |
| `clang64-test passed`, `aarch64-clang-test passed` | each machine |

Automated: make test64

---

## 078 · make on TheTaaJ: files that know when they changed

[The entry](journal/078-make-on-taaj.md)

**1. The PC: make builds the C programs**

```
make run-disk
make run64
```

`make run-disk` now puts `/make` on the disk, and `/src/libc/programs/Makefile` with the programs' sources. Close QEMU before running it. The disk must be one TheTaaJ mounts, for its files to get stamps: any run disk is.

| Type | You should see |
|---|---|
| `cd /src/libc/programs` | the prompt says `taaj:/src/libc/programs>` |
| `time with programs make` | `tcc chello.c -o chello` and ten more lines like it, then `took` about 25 s |
| `with programs make` | `make: nothing to be done for all` |
| `with files append cprimes.c /* changed */` | `cprimes.c: 2507 bytes` |
| `with programs make` | `tcc cprimes.c -o cprimes`, and nothing else |
| `./cprimes 100` | `cprimes: 25 primes below 100` (the one just built; a bare `cprimes` is the root's) |

**2. AArch64**

```
make run-aarch64-disk
make run-aarch64
```

The same as part 1; the first make takes about 43 s.

**3. The tests by themselves**

```
make make64-test
make aarch64-make-test
```

| Look for | Meaning |
|---|---|
| `make on TheTaaJ (x86_64) built prog with tcc, then only what each change put out of date; -n, -t, a failure, a refusal; main.o, util.o and prog byte for byte the host's tcc's` | every step, and the comparison (`aarch64` likewise) |
| `make64-test passed`, `aarch64-make-test passed` | each machine |

Automated: make test64

---

## 079 · Pipes and redirections: a program's input and output, chosen by the program that starts it

[The entry](journal/079-pipes-and-redirections.md)

**1. The PC: a recipe with a redirection**

```
make run-disk
make run64
```

Close QEMU before `make run-disk`. The Makefile on the disk has a new target, `primes.txt`.

| Type | You should see |
|---|---|
| `cd /src/libc/programs` | the prompt says `taaj:/src/libc/programs>` |
| `with programs make primes.txt` | `tcc cprimes.c -o cprimes` (if it was not built yet), then `./cprimes 100 > primes.txt` |
| `with files cat primes.txt` | `cprimes: 25 primes below 100`: what cprimes printed, in the file |
| `with programs make primes.txt` | `make: 'primes.txt' is up to date` |

**2. AArch64**

```
make run-aarch64-disk
make run-aarch64
```

The same as part 1.

**3. The tests by themselves**

```
make pipe64-test
make aarch64-pipe-test
```

| Look for | Meaning |
|---|---|
| `pipes on TheTaaJ (x86_64): 58 checks of pipes, file actions, system, popen and the environment passed; make ran recipes with <, >, \| and 2>&1` | every check, and make's recipes (`aarch64` likewise) |
| `pipe64-test passed`, `aarch64-pipe-test passed` | each machine |

Automated: make test64

---

## 080 · Fast tests: TaajFS stops reading the whole disk at every write, programs load in big reads, and the long boots run side by side

[The entry](journal/080-fast-tests.md)

**1. The PC: a build and a big program**

```
make run-disk
make run64
```

Close QEMU before `make run-disk`.

| Type | You should see |
|---|---|
| `time source /src/build` | the C library and 11 programs built; `took` well under two minutes (it was over ten) |
| `time with readonly ls` | `took` a fraction of a second |

**2. AArch64**

```
make run-aarch64-disk
make run-aarch64
```

The same as part 1.

**3. The tests by themselves**

```
make test64
```

| Look for | Meaning |
|---|---|
| `test64: all passed`, in 14 to 16 minutes | every part |

Automated: make test64

---

## 081 · A small shell: `sh -c`, so that system, popen and make run commands as POSIX says

[The entry](journal/081-a-small-shell.md)

**1. The PC**

```
make run-disk
make run64
```

Close QEMU before `make run-disk`.

| Type | You should see |
|---|---|
| `with programs sh -c 'echo one && echo two; false \|\| echo three'` | `one`, `two`, `three` |
| `cd /src/libc/programs` | |
| `with programs sh -c 'echo c*.c'` | `cask.c cfile.c ... cwords.c`, the C files that start with c |
| `with programs sh -c 'N=$(cprimes 100); echo "said: $N"'` | `said: cprimes: 25 primes below 100` |
| `with programs sh -c 'cd /nowhere \|\| echo no such place'` | `sh: cd: /nowhere: no such directory`, then `no such place` |
| `with programs sh -c 'for f in *; do echo $f; done'` | `sh: for is not in this shell yet`, `sh exited with code 2` |

**2. AArch64**

```
make run-aarch64-disk
make run-aarch64
```

The same as part 1.

**3. The tests by themselves**

```
make test64
```

| Look for | Meaning |
|---|---|
| `pipes on TheTaaJ (x86_64): 74 checks ... passed; sh ran a list and a script` | the shell, on the PC; the same for aarch64 |
| `test64: all passed` | every part |

Automated: make test64

---

## 082 · Control flow in sh: if, loops, case, functions, `${X%.c}` and `$((...))`

[The entry](journal/082-control-flow-in-sh.md)

**1. The PC**

```
make run-disk
make run64
```

Close QEMU before `make run-disk`.

| Type | You should see |
|---|---|
| `cd /src/libc/programs` | |
| `with programs sh -c 'for f in c*.c; do echo "C: $f"; done'` | `C: cask.c` ... `C: cwords.c`, one line for each |
| `with programs sh -c 'n=0; while [ $n -lt 3 ]; do n=$((n + 1)); echo "round $n"; done'` | `round 1`, `round 2`, `round 3` |
| `with programs sh -c 'f() { echo "f got $# arguments: $*"; }; f a "b c"'` | `f got 2 arguments: a b c` |
| `with programs sh -c 'for f in cask.c notes; do case $f in *.c) echo "$f: C";; *) echo "$f: other";; esac; done'` | `cask.c: C`, `notes: other` |
| `with programs sh -c 'f=/src/libc/programs/cask.c; echo ${f##*/} ${f%.c}'` | `cask.c /src/libc/programs/cask` |
| `with programs sh -c 'cprimes 20 \| while read a b c; do echo "[$c] [$a]"; done'` | `[primes below 20] [cprimes:]` |
| `with programs sh -c 'cat << END'` | `sh: a here-document, <<, is not in this shell yet`, `sh exited with code 2` |

**2. AArch64**

```
make run-aarch64-disk
make run-aarch64
```

The same as part 1.

**3. The tests by themselves**

```
make test64
```

| Look for | Meaning |
|---|---|
| `pipes on TheTaaJ (x86_64): 82 checks ... passed; sh ran a list and a script with if, for, while read, case and a function` | the shell, on the PC; the same for aarch64 |
| `test64: all passed` | every part |

Automated: make test64

---

## 083 · The C library by make: TheTaaJ's C library and its programs built by make on TheTaaJ

[The entry](journal/083-the-c-library-by-make.md)

**1. The PC**

```
make run-disk
make run64
```

Close QEMU before `make run-disk`.

| Type | You should see |
|---|---|
| `cd /src/libc/c` | |
| `time with programs make` | each command (`cd . && tcc -c format.c`, ... `cd ../programs && tcc -L.. sh.c -o sh`), then `took ... s` (about 80 s) |
| `with programs make` | `make: nothing to be done for all` |
| `with programs ../programs/sh -c 'for p in ../programs/c*o; do echo "made: ${p##*/}"; done; echo "$((6 * 7))"'` | `made: chello`, `made: cstdio`, `42` |

**2. AArch64**

```
make run-aarch64-disk
make run-aarch64
```

The same as part 1 (the make takes about 130 s).

**3. The tests by themselves**

```
make libmake64-test aarch64-libmake-test
make test64
```

| Look for | Meaning |
|---|---|
| `make on TheTaaJ (x86_64) built the C library and its 12 programs ... all 76 files byte for byte the host's tcc's` | the library and programs, by make, on the PC; the same for aarch64 |
| `test64: all passed` | every part |

Automated: make libmake64-test aarch64-libmake-test

---

## 084 · SATA disks: an AHCI driver, so TheTaaJ's disk can be the kind every PC has

[The entry](journal/084-sata-disks.md)

**1. The PC, with the disk on SATA**

```
make run64 RUN_DISK_BUS=sata RUN_DISK=build/sata-disk.img
```

A new 16 MiB disk is made the first time (your `build/taaj-disk.img` is not touched). In the terminal's log:

| Look for | Meaning |
|---|---|
| `[pci] 00:03.0 AHCI controller: registers 0x...+0x1000, 132 KiB DMA at 0x..., MSI - handed to init` | the kernel found the controller and set up its MSI |
| `[init] started: registry display fs ahci nic net shell kbd; supervising` | init started `ahci`, not `blk` |
| `[ahci] AHCI 1.0 controller at 00:03.0, 6 ports; disk on port 0: QEMU HARDDISK, 32768 sectors (16 MiB), MSI interrupts` | the disk's IDENTIFY answer |

In the QEMU window:

| Type | You should see |
|---|---|
| `disk` | `disk: 32768 sectors of 512 bytes (16384 KiB)` |
| `disk check` | `disk check: all 9 checks passed` |
| `write sata hello` | `sata: 6 bytes` |
| `cat sata` | `hello` |
| `wc sata` | `sata: 1 line, 1 word, 6 bytes` |
| `disk stall 3` | `disk: the driver will answer nothing for 3 s`; in the log, `[init] ahci has not answered for 2 s - stopping it`, `[init] ahci ended with code -1001 - restarting it`, and the `[ahci] AHCI 1.0 controller ...` line again |
| `disk read 0` | `0000  4a 41 46 53 04 00 00 00 ...  JAFS............` |
| `cat sata` | `hello` |

Close QEMU, then on the host:

| Type | You should see |
|---|---|
| `tools/tfstool-rs/target/release/tfstool get build/sata-disk.img sata` | `hello` |

**2. A q35: the chipset's own AHCI controller, under UEFI**

```
qemu-system-x86_64 -machine q35 -m 512M -bios /usr/share/ovmf/OVMF.fd -cdrom build/image64.iso -serial stdio \
    -drive file=build/sata-disk.img,format=raw,if=none,id=d0 -device ide-hd,drive=d0,bus=ide.3
```

| Look for / Type | You should see |
|---|---|
| (the log) | `[pci] 00:1f.2 AHCI controller: ...` and `[ahci] AHCI 1.0 controller at 00:1f.2, 6 ports; disk on port 3: QEMU HARDDISK, 32768 sectors (16 MiB), MSI interrupts` (the boot CD is on port 2) |
| `cat sata` | `hello`, written in part 1 |
| `disk` | `disk: 32768 sectors of 512 bytes (16384 KiB)` |

**3. VMware (not tested by me)**

```
qemu-img convert -O vmdk build/sata-disk.img build/sata-disk.vmdk
```

A new VMware VM: firmware **UEFI** (the BIOS loader cannot read a SATA CD, see "What is still missing"), `build/image64.iso` as its CD, and `sata-disk.vmdk` as an existing disk on its **SATA** controller. Then the same steps as part 1. Its log goes to the VM's serial port, if one is added and sent to a file.

**4. The tests by themselves**

```
make ahci64-test
make test64
```

| Look for | Meaning |
|---|---|
| `ahci drove the disk on a PC's added AHCI controller (port 2, past a CD drive) and on a q35's own (port 3, past the boot CD): ...` | both machines |
| `test64: all passed` | every part |

Automated: make ahci64-test

---

## 085 · NVMe disks: a driver for the other disk a modern PC has

[The entry](journal/085-nvme-disks.md)

**1. The PC, with the disk on NVMe**

```
make run64 RUN_DISK_BUS=nvme RUN_DISK=build/nvme-disk.img
```

A new 16 MiB disk is made the first time (your `build/taaj-disk.img` is not touched). In the terminal's log:

| Look for | Meaning |
|---|---|
| `[pci] 00:03.0 NVMe controller: registers 0x...+0x2000, 148 KiB DMA at 0x..., MSI-X - handed to init` | the kernel found the controller; +0x2000 is BAR 0 cut short of its MSI-X table |
| `[init] started: registry display fs nvme nic net shell kbd; supervising` | init started `nvme`, not `blk` |
| `[nvme] NVMe 1.4 controller at 00:03.0: QEMU NVMe Ctrl; namespace 1, 32768 sectors (16 MiB), 128 KiB a command, MSI-X interrupts` | the controller's and the namespace's IDENTIFY answers |

In the QEMU window:

| Type | You should see |
|---|---|
| `disk` | `disk: 32768 sectors of 512 bytes (16384 KiB)` |
| `disk check` | `disk check: all 9 checks passed` |
| `write nvme hello` | `nvme: 6 bytes` |
| `cat nvme` | `hello` |
| `wc nvme` | `nvme: 1 line, 1 word, 6 bytes` |
| `disk stall 3` | `disk: the driver will answer nothing for 3 s`; in the log, `[init] nvme has not answered for 2 s - stopping it`, `[init] nvme ended with code -1001 - restarting it`, and the `[nvme] NVMe 1.4 controller ...` line again |
| `disk read 0` | `0000  4a 41 46 53 04 00 00 00 00 10 00 00 00 10 00 00  JAFS............` |
| `cat nvme` | `hello` |

Close QEMU, then on the host:

| Type | You should see |
|---|---|
| `tools/tfstool-rs/target/release/tfstool get build/nvme-disk.img nvme` | `hello` |

**2. A q35 under UEFI, with a controller that moves 16 KiB a command**

```
qemu-system-x86_64 -machine q35 -m 512M -bios /usr/share/ovmf/OVMF.fd -cdrom build/image64.iso -serial stdio \
    -drive file=build/nvme-disk.img,format=raw,if=none,id=n0 -device nvme,serial=taaj0002,drive=n0,mdts=2
```

| Look for / Type | You should see |
|---|---|
| (the log) | `[pci] 00:03.0 NVMe controller: registers 0xc000000000+0x2000, ...` (a 64-bit BAR above 4 GiB) and `[nvme] NVMe 1.4 controller at 00:03.0: QEMU NVMe Ctrl; namespace 1, 32768 sectors (16 MiB), 16 KiB a command, MSI-X interrupts` |
| `cat nvme` | `hello`, written in part 1 |
| `disk` | `disk: 32768 sectors of 512 bytes (16384 KiB)` |
| `disk check` | `disk check: all 9 checks passed` (each 256-sector read is eight commands) |

**3. The tests by themselves**

```
make nvme64-test
make test64
```

| Look for | Meaning |
|---|---|
| `nvme drove the disk on a PC's added NVMe controller (a request a command) and on a q35's (16 KiB a command): ...` | both machines |
| `test64: all passed` | every part |

Automated: make nvme64-test

---

## 086 · Power-off and reboot: ACPI in user space, and an orderly shutdown

[The entry](journal/086-poweroff-and-reboot.md)

**1. Switch off, with a file written just before**

```
make run64 RUN_DISK=build/power-disk.img
```

A new 16 MiB disk is made the first time (your `build/taaj-disk.img` is not touched). In the terminal's log:

| Look for | Meaning |
|---|---|
| `[acpi] power: PM1a control 0x604, reset 0xcf9 <- 0x6 (the PC's; the FADT names none), DSDT ... bytes at 0x... - handed to init` | the kernel read the FADT and handed on the controls |
| `[init] started: registry display fs blk nic net shell kbd power; supervising` | init started `power` |
| `[power] ACPI: off is sleep type 0/0 (\_S5); reset is 0x6 into port 0xcf9; ready` | `power` read `\_S5` from the DSDT |

In the QEMU window:

| Type | You should see |
|---|---|
| `write note before-off` | `note: 11 bytes` |
| `cat note` | `before-off` |
| `poweroff` | `Switching off...`; in the log, `[init] switching off: stopping the services`, then `[init] stopped shell`, `kbd`, `net`, `nic`, `fs`, `blk`, `display`, `registry`, and last `[power] switching off: sleep type 0/0 into PM1 control (ACPI S5)`. The QEMU window closes by itself, and `make` returns |

Then on the host:

| Type | You should see |
|---|---|
| `tools/tfstool-rs/target/release/tfstool get build/power-disk.img note` | `before-off` |

**2. Reboot**

```
make run64 RUN_DISK=build/power-disk.img
```

| Type | You should see |
|---|---|
| `reboot` | `Resetting...`; in the log, `[init] resetting: stopping the services`, the services stopped, `[power] resetting: 0x6 into port 0xcf9`, then `Hello from TheTaaJ!` again: the machine starts over, in the same window |
| `cat note` (once the shell is back) | `before-off` |

**3. A q35 under UEFI: the FADT's own reset register**

```
qemu-system-x86_64 -machine q35 -m 512M -bios /usr/share/ovmf/OVMF.fd -cdrom build/image64.iso -serial stdio \
    -drive file=build/power-disk.img,format=raw,if=none,id=d0 -device virtio-blk-pci,drive=d0
```

| Look for / Type | You should see |
|---|---|
| (the log) | `[acpi] power: PM1a control 0x604, reset 0xcf9 <- 0xf, DSDT ... - handed to init` (no "the PC's": this FADT names its reset register) |
| `cat note` | `before-off` |
| `poweroff` | the services stopped, `[power] switching off: ...`, and QEMU ends by itself |

**4. AArch64: PSCI**

```
make run-aarch64 RUN_A64_DISK=build/aarch64/power-disk.img
```

(A new disk of its own; your `build/aarch64/taaj-disk.img` is not touched.)

| Look for / Type | You should see |
|---|---|
| (the log) | `[psci] power: SYSTEM_OFF and SYSTEM_RESET - handed to init` and `[power] PSCI: SYSTEM_OFF and SYSTEM_RESET; ready` |
| `write note arm` | `note: 4 bytes` |
| `poweroff` | `Switching off...`, the services stopped, `[power] switching off (PSCI)`, `[psci] SYSTEM_OFF`, and QEMU ends by itself (no Ctrl+A X needed) |

**5. The tests by themselves**

```
make power64-test
make aarch64-power-test
make test64
```

| Look for | Meaning |
|---|---|
| `poweroff and reboot worked on a PC and a q35: ...` | the five x86 machines |
| `poweroff and reboot worked on AArch64: ...` | the two AArch64 machines |
| `test64: all passed` | every part |

Automated: make power64-test

---

## 087 · Intel Ethernet: an e1000 driver, beside nic

[The entry](journal/087-e1000-intel-ethernet.md)

**1. The 82540EM (QEMU's `e1000`): polled**

```
make run64 RUN_NIC=e1000 RUN_DISK=build/e1000-disk.img
```

A new 16 MiB disk is made the first time (your `build/taaj-disk.img` is not touched). In the terminal's log:

| Look for | Meaning |
|---|---|
| `[pci] 00:04.0 Intel Ethernet card: registers 0xfeb80000+0x20000, 104 KiB DMA at 0x..., no interrupt (polled) - handed to init` | the kernel found the card and handed it on, without an interrupt (it has no MSI) |
| `[init] started: registry display fs blk e1000 net shell kbd power; supervising` | init chose `e1000`, not `nic` |
| `[e1000] Intel 82540EM at 00:04.0: address 52:54:00:12:34:56, link up, rings of 32 and 16, polled` | the driver reset the card and read its address |
| `[net] this machine is 10.0.2.15/24 on card 52:54:00:12:34:56, with its router at 10.0.2.2` | the network service asked the new driver who it is, as it asks `nic` |

In the QEMU window:

| Type | You should see |
|---|---|
| `netinfo` | `address  10.0.2.15/24`, `router   10.0.2.2`, `card     52:54:00:12:34:56` |
| `ping 10.0.2.2 3` | three lines `56 bytes from 10.0.2.2: seq=N ttl=255 time under 10 ms`, then `3 sent to 10.0.2.2, 3 answered` |
| `poweroff` | `Switching off...`; in the log `[init] stopped net`, then `[init] stopped e1000` (the card's driver, in nic's place), `fs`, `blk`, ..., and QEMU ends by itself |

**2. The 82574L (QEMU's `e1000e`): MSI**

```
make run64 RUN_NIC=e1000e RUN_DISK=build/e1000-disk.img
```

| Look for / Type | You should see |
|---|---|
| (the log) | `[pci] 00:04.0 Intel Ethernet card: registers 0xfeb80000+0x20000, 104 KiB DMA at 0x..., MSI - handed to init` |
| (the log) | `[e1000] Intel 82574L at 00:04.0: address 52:54:00:12:34:56, link up, rings of 32 and 16, MSI interrupts` |
| `ping 10.0.2.2 3` | `3 sent to 10.0.2.2, 3 answered` |

**3. The virtio card, as before**

```
make run64 RUN_DISK=build/e1000-disk.img
```

| Look for / Type | You should see |
|---|---|
| (the log) | `[nic] virtio network card at 00:04.0: ...` and `nic` (not e1000) in init's started line |
| `ping 10.0.2.2 3` | `3 sent to 10.0.2.2, 3 answered` |

**4. The tests by themselves**

```
make e1000-64-test
make net64-test
make test64
```

| Look for | Meaning |
|---|---|
| `wire: ok: 39 frames from 52:54:00:12:34:56: ...` (twice) | niccheck over the 82540EM and the 82574L, counted by the host's end of the wire |
| `host: ok: 5 checks; 3 connections from the machine served, 300029 bytes` | TCP over the 82574L |
| `e1000-64-test passed` | all four |
| `test64: all passed` | every part |

Automated: make e1000-64-test

---

## 088 · USB: an xHCI driver, with keyboards and mice

[The entry](journal/088-usb-xhci-keyboard-mouse.md)

**1. A USB keyboard and mouse**

```
make run64 RUN_USB=yes RUN_DISK=build/usb-disk.img
```

A new 16 MiB disk is made the first time (your `build/taaj-disk.img` is not touched). In the terminal's log:

| Look for | Meaning |
|---|---|
| `[pci] 00:05.0 USB controller: registers 0xfeb90000+0x3000, 276 KiB DMA at 0x..., MSI-X - handed to init` | the kernel found QEMU's xHCI controller and handed it on, cut short at its MSI-X table |
| `[init] started: registry display fs blk nic net shell kbd usb power; supervising` | init started `usb` |
| `[usb] xHCI 1.0 controller at 00:05.0: 8 ports, 0 scratchpad pages, MSI-X interrupts` | the driver reset and started the controller |
| `[usb] port 5: keyboard (0627:0001, high speed) ready` | the keyboard was enumerated and switched to the boot protocol |
| `[usb] port 6: mouse (0627:0001, high speed) ready` | the mouse too |

In the QEMU window (QEMU sends what you type to the keyboard that came last: the USB one):

| Do | You should see |
|---|---|
| type `echo hello from usb` and Enter | `hello from usb` |
| hold a letter key down for a second | the letter once, then repeating after half a second |
| click in the window (QEMU then gives it the mouse; Ctrl+Alt+G gives it back), move the mouse | the pointer moves |
| `poweroff` | in the log, `[init] stopped shell`, then `[init] stopped usb`, `kbd`, ..., and QEMU ends by itself |

**2. Plugging in and pulling out**

In the same machine, open QEMU's monitor with Ctrl+Alt+2 (Ctrl+Alt+1 goes back):

| Type in the monitor | In the log |
|---|---|
| `device_add usb-kbd,id=k2,bus=xhci.0` | `[usb] port 7: keyboard (0627:0001, high speed) ready` |
| `device_del k2` | `[usb] port 7: unplugged` |

**3. The tests by themselves**

```
make usb64-test
make test64
```

| Look for | Meaning |
|---|---|
| `USB worked: a keyboard typed (MSI-X, MSI under UEFI, polled), a held key repeated, a mouse clicked where it was, a disk was named, and a keyboard came and went` | the four machines of `usb64-test` |
| `test64: all passed` | every part |

---

## 089 · USB sticks: mass storage, and a stick as the system's disk

[The entry](journal/089-usb-sticks.md)

**1. A USB stick as the system's disk**

```
make run64 RUN_DISK_BUS=usb RUN_USB=yes RUN_DISK=build/usb-disk.img
```

A new 16 MiB disk is made the first time (your `build/taaj-disk.img` is not touched); here it is plugged in as a USB stick, with a USB keyboard and mouse beside it. In the terminal's log:

| Look for | Meaning |
|---|---|
| `[pci] 00:04.0 USB controller: registers 0xfebb0000+0x3000, 408 KiB DMA at 0x..., MSI-X - handed to init` | the controller, with room for the stick's buffers (408 KiB) |
| `[usb] port 1: disk "QEMU QEMU HARDDISK" (46f4:0001, SuperSpeed), 32768 sectors (16 MiB) ready` | the stick answered INQUIRY, TEST UNIT READY, READ CAPACITY |
| `[fs] ready: TaajFS on the disk, ... blocks free` | fs found the volume on the stick, through `usb` |
| no `[blk]`, `[ahci]` or `[nvme]` lines | there is no other disk |

In the QEMU window:

| Type | You should see |
|---|---|
| `disk` | `disk: 32768 sectors of 512 bytes (16384 KiB)` |
| `disk check` | `disk check: all 9 checks passed` |
| `write hello on the stick`, then `cat hello` | `on the stick` |
| `disk stall 3` | `[init] usb has not answered for 2 s - stopping it`, a second `[usb] xHCI ...` line and the stick `ready` again; then `cat hello` still works |
| `poweroff` | `[init] stopped shell`, `kbd`, ..., `[init] stopped fs`, then `[init] stopped usb` (after fs: it is the disk's driver) |

After QEMU ends, on the host:

```
tools/tfstool-rs/target/release/tfstool get build/usb-disk.img hello
```

prints `on the stick`.

**2. No stick, no disk**

```
make run64 RUN_DISK_BUS=usb RUN_USB=yes RUN_DISK=build/usb-disk.img RUN_DISK_ARGS="-device qemu-xhci,id=xhci"
```

(`RUN_DISK` still names the disk the programs are copied to; `RUN_DISK_ARGS` leaves it out of the machine.) The log shows `[fs] no disk (nothing in the drive): files in memory only`.

**3. A stick beside another disk**

```
make run64 RUN_USB=yes RUN_USB_ARGS="-device qemu-xhci,id=xhci -drive if=none,id=s,format=raw,file=build/usb-disk.img -device usb-storage,bus=xhci.0,drive=s" RUN_DISK=build/other-disk.img
```

(`build/usb-disk.img` from 1 is the stick; a second new disk, `build/other-disk.img`, is the system's.) The stick is started (`[usb] port ...: disk "QEMU QEMU HARDDISK" ... ready`), but `[blk]` serves the system's disk.

2 and 3 are the `polled` and `pc` machines of `usb64-test`.

**4. The tests by themselves**

```
cd usb && cargo test
make usb64-test
make test64
```

| Look for | Meaning |
|---|---|
| `test result: ok. 24 passed` | the controller, enumeration and the stick against the simulator |
| `USB worked: ... and a stick was the system's disk - across a restart of its driver` | the five machines of `usb64-test` |
| `test64: all passed` | every part |

---

## 090 · Booting from a USB stick

[The entry](journal/090-booting-from-a-usb-stick.md)

**1. Booting from a USB stick, in QEMU**

```
make run64-stick
```

This makes `build/stick64.img`: the boot image, plus a 16 MiB TaajFS partition from `build/stick-disk.img` (made the first time, with the programs on it; your `build/taaj-disk.img` is not touched). It then boots it as a USB stick, with no CD and no other disk, and a USB keyboard and mouse. In the terminal's log:

| Look for | Meaning |
|---|---|
| `  loader         TheTaaJBoot (BIOS)` | SeaBIOS ran the stick's MBR, which loaded stage1, and stage2 read the kernel through int 13h |
| `[usb] port 1: disk "QEMU QEMU HARDDISK" (46f4:0001, SuperSpeed), 53848 sectors (26 MiB) ready` | the kernel's usb driver found the same stick |
| `[fs] TaajFS partition: sectors 20480 to 53247` | fs found partition 3 in the stick's MBR |
| `[fs] ready: TaajFS on the disk, ... blocks free` | and mounted it |

In the QEMU window (typing goes to the USB keyboard):

| Type | You should see |
|---|---|
| `ls` | the programs, `welcome`, ... |
| `write hello from the stick`, then `cat hello` | `from the stick` |
| `poweroff` | `[init] stopped fs`, then `[init] stopped usb` |

Then, on the host:

```
tools/tfstool-rs/target/release/tfstool get build/stick64.img hello
```

prints `from the stick`: tfstool finds the TaajFS partition in the image too.

**2. The same stick under UEFI**

```
make run64-stick-uefi
```

The log shows `  loader         TheTaaJBoot (UEFI)`, and the rest as in 1. (`make run64-stick-uefi` makes the image again from `build/stick-disk.img`; see What is still missing.)

**3. On a real USB stick** (all data on the stick is lost; check the device name twice)

```
make stick64
lsblk                                   # find the stick, say /dev/sdX
sudo dd if=build/stick64.img of=/dev/sdX bs=4M conv=fsync
```

Then boot the PC from the stick (its boot menu: often F12, F11 or Esc). This is R7. Nothing here has run on real hardware yet.

**4. The tests by themselves**

```
cd taajfs && cargo test
make stick64-test
make test64
```

| Look for | Meaning |
|---|---|
| `test result: ok. 64 passed` | TaajFS, including the partition table |
| `Booting from a USB stick worked: the MBR, stage1 and stage2 through int 13h (BIOS), the EFI system partition (UEFI), TaajFS in the stick's partition; and the loader read a SATA CD` | the three machines of `stick64-test` |
| `test64: all passed` | every part |

---

## 091 · First boot outside QEMU: VMware

[The entry](journal/091-first-boot-in-vmware.md)

**1. In VMware Workstation** (or any VMware)

```
make stick64
qemu-img convert -f raw -O vmdk build/stick64.img build/stick64.vmdk
```

Copy `build/stick64.vmdk` to the host. If VMware's shared folder is set up: `sudo vmhgfs-fuse .host:/ /mnt/hgfs -o allow_other`, then `cp build/stick64.vmdk /mnt/hgfs/<share>/`.

Make a new VM: "Other 64-bit", 1–2 GB of memory, an existing disk (`stick64.vmdk`) attached as **SATA** (not SCSI: TheTaaJ has no driver for VMware's SCSI controllers), BIOS firmware. To see the log, add a serial port that writes to a file.

| Look for | Meaning |
|---|---|
| `framebuffer    1024x768, 32 bpp, ...` in the boot info | the loader found the video BIOS's mode list (bug 1) |
| `[irq] APIC timer at 100 Hz (bus clock 4 MHz), TSC ... MHz: stated by the hypervisor (the PIT measured ...)` | the clock frequencies came from CPUID leaf 0x40000010 (bug 2) |
| `[selftest] timer: 10 ticks in ... ms (expected 100)` | about 100 on boots 3 and 4; 200–220 on others (see "Not explained"). The test passes up to 300 |
| `[ahci] ... disk on port 0: VMware Virtual SATA Hard Drive, 53848 sectors` | VMware's AHCI controller works with our driver |
| `[fs] TaajFS partition: sectors 20480 to 53247` | the stick's TaajFS partition |

On the screen, a terminal window opens. Type `ls`: 39 files and 4 directories.

**2. The same VM under UEFI, with USB**

Power the VM off, then:
- Settings → Options → Advanced: firmware **UEFI**, Secure Boot off;
- Settings → Add… → USB Controller → **USB 3.2** (1.1 and 2.0 are UHCI and EHCI, which TheTaaJ does not drive);
- in the VM's `.vmx` file: `keyboard.vusb.enable = "TRUE"` and `mouse.vusb.enable = "TRUE"`.

| Look for | Meaning |
|---|---|
| `  loader         TheTaaJBoot (UEFI)` | VMware's UEFI ran our loader from the EFI system partition |
| `[usb] xHCI 1.20 controller at 03:00.0: 8 ports, 0 scratchpad pages, MSI interrupts` | VMware's xHCI controller |
| `[usb] port 6: keyboard (0e0f:0006, full speed) ready` | VMware's USB keyboard: typing goes through it |
| `[usb] port 5: 0e0f:0003, ..., an input device without the boot protocol (class 0x03) - not driven` | the absolute mouse, which needs a report parser - **once**, not three times |
| `[usb] port 7: 0e0f:0002, ..., a hub (class 0x09) - not driven` (and port 8) | VMware's hubs, once each |

Type `ls`: the keys come through USB now.

**3. Four CPUs and power off**

Settings → Processors: 4 (or 2). Boot, then type `write hello kept across a reboot`, `cat hello`, `poweroff`.

| Look for | Meaning |
|---|---|
| `[smp] 4 CPUs awake: CPU 1, 2, 3 started through the page at 0x2000` | INIT/SIPI woke VMware's CPUs |
| `[selftest] wake-ups: ... ran on an idle one ... us later` | interrupts between CPUs; about 60 µs in VMware |
| `[init] stopped shell`, ..., `[init] stopped fs`, `[init] stopped ahci`, ... | services stopped in order, fs before the disk's driver |
| `[power] switching off: sleep type 0/0 into PM1 control (ACPI S5)` | and the VM switches itself off |

Boot again and type `cat hello`: `kept across a reboot`.

**4. In QEMU**

```
make run64
```

The log says `TSC ... MHz: measured against the PIT` (QEMU without KVM gives no timing leaf), `10 ticks in 99 ms` or `100 ms`, and the screen is 1024x768 as before.

**5. Undriven USB devices, in QEMU**

```
make run64 RUN_USB=yes RUN_USB_ARGS="-device qemu-xhci,id=xhci -device usb-kbd,bus=xhci.0 -device usb-tablet,bus=xhci.0 -device usb-hub,bus=xhci.0"
```

The log names the tablet (`an input device without the boot protocol`) and the hub once each, and the USB keyboard types.

**6. The tests by themselves**

```
cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu hypervisor
make boot64-test stick64-test usb64-test
make test64
```

| Look for | Meaning |
|---|---|
| `test result: ok. 3 passed` | CPUID answers decoded: VMware believed, Hyper-V and nonsense refused |
| `boot64-test passed`, `stick64-test passed` | the VESA change still finds QEMU's mode |
| `usb64-test passed` | among the rest, the tablet and the hub are named once each |
| `test64: all passed` | every part |

---

## 092 · Descriptors for a child: inheritance, close-on-exec, here-documents and `exec`

[The entry](journal/092-descriptors-for-a-child.md)

**1. The PC**

```
make run-disk
make run64
```

Close QEMU before `make run-disk`. Type each line in TheTaaJ's shell, exactly as written (the `\$` in the first line is meant).

| Type | You should see |
|---|---|
| `with programs sh -c 'echo "cat <<END" > h.sh; echo "six sevens: \$((6 * 7))" >> h.sh; echo END >> h.sh'` | nothing; `sh` exits with code 0. h.sh now holds a here-document |
| `with programs sh h.sh` | `six sevens: 42` |
| `with programs sh -c 'exec 3< h.sh; read -r a <&3; read -r b <&3; echo "[$a] [$b]"'` | `[cat <<END] [six sevens: $((6 * 7))]`: two lines read through descriptor 3 |
| `with programs sh -c '{ echo first; cprimes 10; echo last; } > g.txt; cat g.txt'` | `first`, `cprimes: 4 primes below 10`, `last`, in that order |
| `with programs sh -c 'n=0; while read l; do n=$((n + 1)); done < h.sh; echo "$n lines"'` | `3 lines`: the loop's variable kept |
| `with programs sh -c 'exec cprimes 10; echo never'` | `cprimes: 4 primes below 10`, and no `never` |
| `with programs sh -c 'a &'` | `sh: running a command in the background, &, is not in this shell yet`, `sh exited with code 2` |

**2. AArch64**

```
make run-aarch64-disk
make run-aarch64
```

The same as part 1.

**3. The tests by themselves**

```
make test64
```

| Look for | Meaning |
|---|---|
| `pipes on TheTaaJ (x86_64): 102 checks ... passed; sh ran a list and a script with if, for, while read, case, a function, exec 3< and a here-document` | inheritance and the shell, on the PC; the same for aarch64 |
| `test64: all passed` | every part |

Automated: make test64

---

## 093 · Faster writes: a commit per megabyte, not per kilobyte

[The entry](journal/093-faster-writes.md)

**1. The PC**

```
make run-disk
make run64
```

Close QEMU before `make run-disk`. `src/tcc/tccgen.c` (273,655 bytes) is one of the TCC sources the disk carries.

| Type | You should see |
|---|---|
| `time with files cp src/tcc/tccgen.c copy.c` | `copy.c: 273655 bytes`, then `took 0.xx s`: well under a second (0.17 s in my scripted boot) |
| `with files cat src/tcc/tccgen.c > cat.c` | nothing: cat's output, a stream, went into cat.c, gathered into a few commits. (Not under `time`: TheTaaJ's shell sends time's "took" line into the redirected file too) |
| `with files wc copy.c` and `with files wc cat.c` | `9197 lines, 32363 words, 273655 bytes` for each, the same as `with files wc src/tcc/tccgen.c` |

**2. AArch64**

```
make run-aarch64-disk
make run-aarch64
```

The same as part 1.

**3. The tests by themselves**

```
make test64
```

| Look for | Meaning |
|---|---|
| `pipes on TheTaaJ (x86_64): 108 checks ... passed` | big writes, stdio and streams, on the PC; the same for aarch64 |
| `test64: all passed` | every part |

Automated: make test64

---

## 094 · Long names: up to 64 bytes on TaajFS

[The entry](journal/094-long-names.md)

**1. The PC**

```
make run-disk
make run64
```

Close QEMU before `make run-disk`. The first long name makes your disk version 5. The Rust `tfstool`, which `make` uses, reads it; the C one never read a disk with directories anyway.

| Type | You should see |
|---|---|
| `with files mkdir a-directory-whose-name-is-longer-than-27` | nothing: the directory's name is 40 bytes |
| `with files cp src/tcc/tccgen.c a-directory-whose-name-is-longer-than-27/the-code-generator-of-tcc-under-a-long-name.c` | `...under-a-long-name.c: 273655 bytes` |
| `with files ls a-directory-whose-name-is-longer-than-27` | `273655  the-code-generator-of-tcc-under-a-long-name.c`, the whole name, then `1 file, 273655 bytes` |
| `with files wc a-directory-whose-name-is-longer-than-27/the-code-generator-of-tcc-under-a-long-name.c` | `9197 lines, 32363 words, 273655 bytes` |
| `with files write this-name-is-sixty-five-bytes-long-which-is-one-more-than-allowed x` | `write: this-name-...-than-allowed: not a valid name`: 65 bytes is one too many |
| `with files mv a-directory-whose-name-is-longer-than-27/the-code-generator-of-tcc-under-a-long-name.c short.c` | nothing; then `with files ls a-directory-whose-name-is-longer-than-27` says `empty` |

After closing QEMU, on the host: `tools/tfstool-rs/target/release/tfstool dump build/taaj-disk.img | grep version` says `format version 5`.

**2. AArch64**

```
make run-aarch64-disk
make run-aarch64
```

The same as part 1.

**3. The tests by themselves**

```
make test64
```

| Look for | Meaning |
|---|---|
| `pipes on TheTaaJ (x86_64): 119 checks ... names of up to 64 bytes on the disk` | long names from C, from sh, and read back by the host's tool; the same for aarch64 |
| `clang64-test passed`, with no "headers not on the disk" line | every clang header is on its disk |
| `test64: all passed` | every part |

Automated: make test64

---

## 095 · Threads in a program: pthreads for real, on every CPU

[The entry](journal/095-threads.md)

**1. The PC**

```
make run-disk
make run64
```

Close QEMU before `make run-disk`. It puts `threads` and `threadcheck` on the disk.

| Type | You should see |
|---|---|
| `with files threads` | after a few seconds, `threads: 30 checks, all passed` |
| `threads speed` | `threads: the same work: 1 thread 0.xx s, 4 threads 0.xx s (N times as fast)`, with N around 3 to 4 on 4 CPUs |
| `threads exit` | `threads: exit(7) from a thread, with others waiting and one spinning`, then `threads exited with code 7` |
| `threadcheck` | `threadcheck: 4 threads, 20000 additions and as many blocks, all passed` |
| `cxxlib` | `c++: 66 checks, all passed` |

**2. AArch64**

```
make run-aarch64-disk
make run-aarch64
```

The same as part 1.

**3. The tests by themselves**

```
make thread64-test
make aarch64-thread-test
make test64
```

| Look for | Meaning |
|---|---|
| `threads on TheTaaJ (x86_64): 30 checks of pthreads on 4 CPUs passed; ...` | every check, exit from a thread, the last thread, Rust threads; the same for aarch64 |
| `test64: all passed` | every part |

Automated: make thread64-test, make aarch64-thread-test, make test64

---

## 096 · A bigger machine: memory taken as it is touched, a limit for each program, and rustc measured

[The entry](journal/096-bigger-machine.md)

**1. The PC**

```
make run-disk
make run64 RUN_MEMORY=4G
```

Close QEMU before `make run-disk`. It puts `bigmem` on the disk. `RUN_MEMORY` is new; it defaults to 512M as before.

| Type | You should see |
|---|---|
| `with files bigmem` | `bigmem: limit 3836 MiB, 0 MiB used at the start`, then `bigmem: 60 threads, 480 MiB of stacks, took N KiB` (a few hundred) and `bigmem: 23 checks, all passed` |
| `bigmem big` | after a few seconds, `bigmem: touched 3072 MiB in N s; it took 3072 MiB; every page kept its word: yes; after munmap: 0 MiB` |
| `with programs bigmem limit` | `bigmem: limit lowered to 64 MiB, raising it refused`, `bigmem: my limit is 64 MiB`, `bigmem: 256 MiB mapped: yes; touching it all`, then `bigmem was killed by the kernel` and, on the serial console, `killed: out of memory - 64 MiB used, its limit is 64 MiB` |
| `bigmem overflow` | `bigmem: a thread with 1 MiB of stack goes 2 MiB deep`, then `bigmem was killed by the kernel` (a page fault under its stack) |
| `bigmem shoot` | `bigmem: unmapping the page another thread is reading`, then `bigmem was killed by the kernel` at once |
| `bigmem report` | `bigmem: my limit is 3836 MiB` |
| `threads speed` | as in entry 095: threads still work, now on 8 MiB stacks |

With `make run64` (512 MB), `bigmem` says a limit of 476 MiB, and `bigmem big` touches what the limit allows.

**2. AArch64**

```
make run-aarch64-disk
make run-aarch64 RUN_MEMORY=4G
```

The same as part 1, the limit 3837 MiB.

**3. The tests by themselves**

```
make bigmem64-test
make aarch64-bigmem-test
make test64
```

| Look for | Meaning |
|---|---|
| `a bigger machine (x86_64, 4 GB): 23 checks of reserved memory, mmap and big stacks passed; ...` | every part above; the same for aarch64 |
| `test64: all passed` | every part, the new two included |

**4. R0, on the host (optional, takes about 20 minutes and 15 GB)**: `build/r0/` holds the rustc source and the scripts, outside git. With cmake and ninja on the PATH, `./x.py build --stage 1 compiler/rustc` in `build/r0/rustc-1.100.0-src`; then `build/r0/measure-all.sh` builds our crates with it and writes each crate's memory and time to `build/r0/measure-*.log`.

Automated: make bigmem64-test, make aarch64-bigmem-test, make test64

---

## 097 · The core basics: the date, a finer clock, signals, and writes that reach the disk

[The entry](journal/097-core-basics.md)

**1. The PC**

```
make run-disk
make run64
```

Close QEMU before `make run-disk`. It puts `basics` on the disk.

| Type | You should see |
|---|---|
| (at boot, in the terminal) | `[clock] the CMOS clock says <today's date and time, UTC>; time is counted from here at N Hz` |
| `basics date` | today's date and time in UTC, e.g. `Wednesday 25 November 2026, 15:32:46 UTC; up 4.333 s` |
| `with programs basics` | `basics: the date is ...`, a few seconds of alarms, then `basics: 33 checks, all passed`. In the terminal, four children: `ended by signal 15 (SIGTERM)`, `exited with code 7`, `ended by signal 6 (SIGABRT)`, `killed: page fault` |
| `basics catch`, then Ctrl+C | `basics: waiting for a line (Ctrl+C to interrupt)`, then `basics: caught SIGINT while waiting for a line - tidying up` |
| `forever`, then Ctrl+C | `forever was stopped`; in the terminal `ended by signal 2 (SIGINT)` |
| `with files basics speed` | `basics: 4 MiB in 64 writes took N ms` (a few hundred) |
| `clib assert` | `libc/programs/clib.c:461: main: assertion failed: number == 2`, then `clib was ended by signal 6 (SIGABRT)` (it was `exited with code 134`) |

In the terminal, `[blk] virtio disk at ...: ..., a write cache (flushed on commit), ...`.

**2. AArch64**

```
make run-aarch64-disk
make run-aarch64
```

The same as part 1. At boot: `[clock] the PL031 says ...`, at 62500000 Hz.

**3. The tests by themselves**

```
make basics64-test
make aarch64-basics-test
make test64
```

| Look for | Meaning |
|---|---|
| `the core basics (x86_64): the date read at boot is the host's (N s apart); 33 checks of the clock, signals and fsync passed; Ctrl+C reached a waiting program's handler; 4 MiB written with flushes` | every part above; the same for aarch64 |
| `test64: all passed` | every part, the new two included |

Automated: make basics64-test, make aarch64-basics-test, make test64

---

## 098 · Two machines: The-Jat and MaK, and what the second one found at once

[The entry](journal/098-two-machines.md)

On The-Jat (no KVM):

```
make run64
```

| Look for | You should see |
|---|---|
| The QEMU command printed by make | `qemu-system-x86_64 -accel tcg ...` |
| The system | It boots as before |

On MaK (KVM), the same command prints `-accel kvm`, and the boot to the shell takes a second or two instead of several. To force emulation there, use `make run64 RUN_ACCEL=tcg`.

```
make libc-test
```

| Look for | Meaning |
|---|---|
| `scan: N checks, all the same as the host's sscanf (a bare 0x: as C says)` | `sscanf` agrees with the host everywhere, and with C on a bare `0x` |

```
make test64
```

| Look for | Meaning |
|---|---|
| `test64: all passed` | Every part, with the bootloader and `check-boot.sh` fixes |

The work split itself is in `docs/who-does-what.md`.

Automated: make libc-test, make test64

---

## 099 · Std's ground, part 1: random numbers, real thread-local storage, signal stacks, SIGCHLD

[The entry](journal/099-std-ground-1.md)

**1. The PC**

```
make run-disk
make run64
```

Close QEMU before `make run-disk`. It puts `ground` on the disk.

| Type | You should see |
|---|---|
| (at boot, in the terminal) | `[random] seeded from 256 timings (no random instruction on this CPU)` |
| `ground random` | `ground: random ` and 32 hex digits, different every time |
| `with programs ground` | after a few seconds `ground: caught the stack overflow on the signal stack`, then `ground: 51 checks, all passed`; in the terminal, its children `exited with code 5`, `exited with code 0`, `ended by signal 15 (SIGTERM)`, `exited with code 3` and `killed: page fault`, then `"ground" exited with code 0` |
| `with files threads` | `threads: 30 checks, all passed`, as before, now with real thread-local storage |

To see the CPU's random instruction used, start QEMU yourself with `-cpu max` added to the `make run64` command line. The kernel then says `[random] seeded from 8 numbers from RDSEED and 256 timings`.

**2. AArch64**

```
make run-aarch64-disk
make run-aarch64
```

The same as part 1. With `-cpu max` instead of `cortex-a72`, the kernel says `... from RNDR ...`.

**3. The tests by themselves**

```
make ground64-test
make aarch64-ground-test
make test64
```

| Look for | Meaning |
|---|---|
| `std's ground (x86_64): the kernel's random numbers seeded with and without a random instruction, different on two boots; 51 checks of getrandom, thread-local storage, signal stacks and SIGCHLD passed; a stack overflow caught on the signal stack` | every part above; the same for aarch64 |
| `test64: all passed` | every part, the new two included |

Automated: make ground64-test, make aarch64-ground-test, make test64

---

## 100 · Std's ground, part 2: poll and select, dl_iterate_phdr, pthread attributes, exec with PATH, directory descriptors, zlib

[The entry](journal/100-std-ground-2.md)

**1. The PC**

```
make run-disk
make run64
```

Close QEMU before `make run-disk`. It puts `ground2` on the disk.

| Type | You should see |
|---|---|
| `with programs ground2` | after a few seconds `ground2: 87 checks, all passed`; in the terminal, its children `exited with code 7` (twice: the program exec started, then the one that exec'd), `ended by signal 15 (SIGTERM)` then `exited with code -1115` (the go-between passing the signal's code on), `exited with code 42` twice, `exited with code 3` twice, `exited with code 4`, and at the end `"ground2" exited with code 0` |

**2. AArch64**

```
make run-aarch64-disk
make run-aarch64
```

The same as part 1.

**3. The tests by themselves**

```
make ground2-64-test
make aarch64-ground2-test
make test64
```

| Look for | Meaning |
|---|---|
| `std's ground, part 2 (x86_64): 87 checks of poll, select, dl_iterate_phdr, getauxval, dlfcn, pthread attributes, exec with PATH, descriptors through exec, argv[0], realpath and zlib passed` | every part above; the same for aarch64 |
| `test64: all passed` | every part, the new two included |

Automated: make ground2-64-test, make aarch64-ground2-test, make test64

---

## 101 · TaajFS version 6: file times, volumes and files over 256 MiB, a rename that replaces, and programs found in /bin

[The entry](journal/101-taajfs-6.md)

**1. The PC**

```
make run-disk
make run64
```

Close QEMU before `make run-disk`.

| Type | You should see |
|---|---|
| `write t one` then `ls -l` | `t` with its size and today's date and time (UTC) |
| `write u two` then `ls -l` | `u` a little later than `t` |
| `mv u t` then `ls` | only `t`: the rename replaced it; `cat t` says `two` |
| `mkdir d` then `mv d t` | `mv: d to t: not a directory`: a directory does not replace a file |
| `mv t d` then `ls d` | `t` went into `d` (a directory as TO means "into it", as before) |

**2. AArch64**

```
make run-aarch64-disk
make run-aarch64
```

The same as part 1.

**3. The tests by themselves**

```
make times64-test
make aarch64-times-test
make test64
```

---

## 102 · Memory for big programs, part 1: mprotect for real, memory given back, a heap that returns it, and copies that cannot race an unmap

[The entry](journal/102-pages.md)

**1. The PC**

```
make run-disk
make run64
```

Close QEMU before `make run-disk`. It puts `pages` on the disk.

| Type | You should see |
|---|---|
| `with programs pages` | after some seconds `pages: N copies went in, M were refused` (the two add up to 20000) and `pages: 54 checks, all passed`, then `"pages" exited with code 0` |
| `mem` before and after | the memory in use back where it was: what pages took, it gave back |

**2. AArch64**

```
make run-aarch64-disk
make run-aarch64
```

The same as part 1.

**3. The tests by themselves**

```
make pages64-test
make aarch64-pages-test
make test64
```

---

## 103 · Memory for big programs, part 2: shared file mappings that are written back, pread and pwrite, and why programs are not loaded page by page yet

[The entry](journal/103-shared-mappings.md)

**1. The PC**

```
make run-disk
make run64
```

Close QEMU before `make run-disk`. It puts the new `pages` on the disk.

| Type | You should see |
|---|---|
| `with programs pages` | `pages: N copies went in, M were refused`, then `pages: 77 checks, all passed`; between them a second `pages` started "for a program" exits with code 0 (the child that writes through a mapping and exits) |
| `ls` afterwards | no `p.file` or `p.exit`: the checks clean up after themselves |

**2. AArch64**

```
make run-aarch64-disk
make run-aarch64
```

The same as part 1.

**3. The tests by themselves**

```
make pages64-test
make aarch64-pages-test
make test64
```

---

## 104 · Tests at full speed: KVM for the test scripts, and the boot test's two typing races

[The entry](journal/104-tests-at-full-speed.md)

On MaK (KVM):

```
make boot64-test
```

| Look for | Meaning |
|---|---|
| `four copies of cprimes at once: took 8.33 s; the 4 CPUs worked for 27.78 s in all` (times vary) | The four copies ran at once under KVM; worked is well over 1.5 times took |
| `boot64-test passed` | Every expected line was found, the cfloat lines wherever they were |

On either machine:

```
make --eval='show-accel: ; @echo $$TAAJ_ACCEL' show-accel
make test64
make test64 TAAJ_ACCEL=tcg
```

| Look for | Meaning |
|---|---|
| `kvm` on MaK, `tcg` on The-Jat | The accelerator the tests use |
| `test64: all passed`, twice | Every part, at full speed and emulated |

---

## 105 · The race hunt: twenty rounds under KVM, a SIGCHLD that came late, and tests that timed the host

[The entry](journal/105-the-race-hunt.md)

On MaK (KVM):

```
make ground64-test
```

| Look for | Meaning |
|---|---|
| `ground: 52 checks, all passed` | Every SIGCHLD of the hundred children was handled before its `waitid` returned |

On either machine:

```
make test64
make test64 TAAJ_ACCEL=tcg
```

| Look for | Meaning |
|---|---|
| `test64: all passed`, twice | Every part, at full speed and emulated |

To hunt for races (run `make test64-shared` first; each round takes about seven minutes on MaK):

```
tools/race-hunt.sh 20
```

| Look for in `build/race-hunt/summary.txt` | Meaning |
|---|---|
| `round N: exit 0, ... failed: none` | A clean round |
| `failed: <part>` | That part failed; `build/race-hunt/round-N/` holds every file the round wrote |

---

## 106 · How we work: pull requests, one reviewer, and the one who merges

[The entry](journal/106-how-we-work.md)

With the reviewer running (in WSL on the laptop):

```
gh pr list --repo TheJaat/TheTaaJ
```

| Look for | Meaning |
|---|---|
| A pull request labelled `review:pass` or `review:changes`, with a comment headed **Review** | The reviewer has looked at it |
| After `merge-ok`: the pull request merged, its branch gone, its journal entry numbered in `docs/journal/README.md` | The reviewer merged it as `how-we-work.md` says |

---

## 107 · Back to branches: no pull requests, conflicts avoided at merge, three machines named

[The entry](journal/107-back-to-branches.md)

From the root of TheTaaJ:

```
ls docs/how-we-work.md docs/review.md
grep -c "pull request\|reviewer" docs/who-does-what.md
make -s test64-list | wc -w
grep -c "^### Now: " docs/who-does-what.md
```

| Look for | Meaning |
|---|---|
| `No such file or directory`, twice | 106's pull-request files are gone |
| `2` | Only rule 14's two lines about pull requests from outside |
| `58` | All of test64's parts, as before |
| `3` | One "Now" table per machine |

---

## 108 · The 20-CPU boot first: test64's parts in 573 s instead of 940

[The entry](journal/108-smp-boot-first.md)

From the root of TheTaaJ, with nothing else booting on the machine:

```
make test64
```

| Look for | Meaning |
|---|---|
| `test64: all passed`, in about 10 minutes under KVM (before: about 16) | The suite no longer stands still |
| `boot64-test passed` and `boot64-uefi-test passed` within seconds of each other, at the end | The two typed boots ran side by side |

---

## 109 · The typed boots wait for the right thing: test64 in 6½ minutes

[The entry](journal/109-typed-boots.md)

From the root of TheTaaJ, with nothing else booting on the machine:

```
make test64 2>&1 | tee build/test64.out
grep "did not run" build/test64.out
```

| Look for | Meaning |
|---|---|
| `test64: all passed`, about 6½ minutes under KVM (before: about 10½) | The waits end when their lines have run |
| Nothing from the `grep` | No typer waited out its time for a line |

---

## 110 · The IPC items: measuring and speeding up messages, and the cycle leak

[The entry](journal/110-ipc-items.md)

Nothing to boot: this changes only `docs/`. To see the items:

```
grep -n '^| K60 \|^| K66 ' docs/who-does-what.md
```

| Look for | You should see |
|---|---|
| `K60` ... `K66` | seven rows under "IPC: speed and the cycle leak", in Era 13 (entry 112 moved them there) |

---

## 111 · The TaajFS items: speed, scale and checking

[The entry](journal/111-fs-items.md)

Nothing to boot: this changes only `docs/`. To see the items:

```
grep -n '^| J70 \|^| J79 ' docs/who-does-what.md
```

| Look for | You should see |
|---|---|
| `J70` ... `J79` | ten rows under "TaajFS version 7", in Era 14 (entry 112 moved them there) |

---

## 112 · Goals, and Eras 13 to 29: every part of TheTaaJ reviewed and given an era

[The entry](journal/112-new-eras.md)

Nothing to boot: this changes only `docs/`. To see the eras and items:

```
grep -n '^## Goals\|^## Era\|kernel stays pure' docs/who-does-what.md
```

| Look for | You should see |
|---|---|
| `## Era 13 · A fast core` | the IPC section (7 items) and the threads section (9 items) |
| `## Goals` | ten goals, before "The machines" |
| `The kernel stays pure` | a line in "Before merging" |
| `## Era 14 · Files: a VFS and TaajFS version 7` | 10 items (J60-J69), then 10 items (J70-J79) |
| `K53` ... `K59` | 7 rows in "Network (Era 12's ground)", after K49 |
| `## Era 15 · Devices: a device manager and confined drivers` | 9 items (K75-K83) and K27 |
| `## Era 16 · Memory: sharing, reclaim and hardening` | 11 items (K84-K94) |
| `## Era 17 · Scheduling: contexts, classes and fairness` | 8 items (K95-K102) and `J80` |
| `## Era 18 · Security: hardening, trust and people` | 11 items (K103-K113) |
| `## Era 19 · Desktop: applications people can use daily` | 14 items (K114-K127) |
| `## Era 20 · The command line and libc` | 11 items (J81-J90 and J82-J91) |
| `## Era 21 · Boot: recoverable, verified and unlimited` | 8 items (K128-K135), MaK-WSL's |
| `## Era 22` ... `## Era 28` | Observability; Services, recovery and configuration; Protocols and the ABI; Build, toolchain and tests; Packages and updates; Time and power; Portability: every architecture (with its tiers table) |
| `## Era 29 · Cryptography and encryption` | 10 items (K176-K185) |
| `## Later eras` | Eras 13 to 29, and the assistant as 30 |

---

## 113 · Fourteen lanes: the eras worked in parallel, and a brief for every new session

[The entry](journal/113-lanes.md)

Nothing to boot: this changes `docs/` and adds two tools.

```
python3 tools/lanes-check.py
sh tools/new-session.sh --help
sh tools/new-session.sh nope
sh tools/new-session.sh crypto
git -C ../TheTaaJ-crypto status --short
grep -n '^15\. \|^16\. ' docs/who-does-what.md
```

| Do | You should see |
|---|---|
| `python3 tools/lanes-check.py` | `270 open items; 258 rows in 14 lanes; 12 named as not in a lane`, then `lanes-check: every open item is in one lane` (the counts change as items are done or added) |
| `sh tools/new-session.sh --help` | the script's comment: what it makes and why |
| `sh tools/new-session.sh nope` | `no lane 'nope'`, then the fourteen lanes, `ipc` to `arch` |
| `sh tools/new-session.sh crypto` | `Lane 'crypto' has its tree: .../TheTaaJ-crypto` and the next steps, or `already there` |
| `git -C ../TheTaaJ-crypto status --short` | nothing |
| the `grep` for rules 15 and 16 | "When `main` moved after `make test64` passed" and "Numbers in code are given at merge too" |
| `docs/start-here.md` | eight parts, from "Who you are" to "When something is unclear" |
| `docs/lanes.md` | "Starting a session", the machines and their lanes, "Across lanes", then fourteen lanes, each with a table of items and waves |

Automated: none (`make test64` doesn't read these files).

---

## 114 · CPU time: what each process has used, in `ps`, `clock()` and `CLOCK_PROCESS_CPUTIME_ID`

[The entry](journal/114-cpu-time.md)

```
make run64
```

| Type | You should see |
|---|---|
| `ps` | A CPU column: `init`, `shell` and the services with small times, each `N.NNN s` |
| `cprimes 24000000 &` then, after a few seconds, `ps` | `cprimes` with a CPU time that grows each time you look |

```
make boot64-test
```

| Look for | Meaning |
|---|---|
| `library: N checks, all passed` | clib's CPU-time checks passed with the rest |
| `boot64-test passed` | `ps` printed the CPU column the test expects |

Automated: `make test64`

---

## 115 · Open files as handles: a descriptor is the file, not its name

[The entry](journal/115-file-handles.md)

Start TheTaaJ:

```
make run64
```

| Type | You should see |
|---|---|
| `with programs handles` | `handles: 45 checks, all passed` |
| `ls` | no `.taaj-removed`, and none of the test's files (`a`, `b`, `d`, `doomed`, `x`, `moved`, `f`, `g`) left |
| `echo hello > note` then `cat note` | `hello`: the shell's streams work as before |
| `mv note memo` then `cat memo` | `hello` |
| `rm memo` then `ls` | `memo` is gone, and there is no `.taaj-removed` |

The same on AArch64 with `make run-aarch64`: `with programs handles` gives the same line.

On the host:

```
cd fileserver && cargo test
```

| Look for | You should see |
|---|---|
| `nodes::tests::open_files_follow_their_file_in_memory` | `ok` |
| `nodes::tests::open_files_follow_their_file_on_disk` | `ok` |
| `nodes::tests::a_removed_open_file_left_by_a_stop_is_removed_at_the_start` | `ok` |
| `nodes::tests::listing_the_root_pages_past_the_hidden_directory` | `ok` |
| `nodes::tests::open_files_are_counted` | `ok` |
| the last line | `test result: ok. 48 passed` |

Automated: `make handles64-test aarch64-handles-test`, and `make test64`.

---

## 116 · The threads and scheduling benchmark: what a switch, a wake-up and a fair share cost today

[The entry](journal/116-sched-bench.md)

```
make schedbench64-test
```

| Look for | You should see |
|---|---|
| `schedbench (kvm):` or `schedbench (tcg):` and a table | A column for 1, 2 and 4 CPUs, every row filled |
| The last row, `4 busy programs, 2 s: CPU each` | About 500 ms each with 1 CPU, 1000 with 2, 2000 with 4 |
| `schedbench64-test passed` | Every measurement ran and every program ended cleanly |

By hand, after `make schedbench64-test` has put `schedbench` on its disk (or with `schedbench` on your own disk):

| Type | You should see |
|---|---|
| `with programs schedbench all 4` | One `schedbench:` line per measurement, ending `schedbench: done in N ms, M ms cpu` |

Automated: `make test64`

---

## 117 · A faster make test64, part 3: nothing built twice, and two failures under load gone

[The entry](journal/117-faster-test64.md)

From the root of TheTaaJ:

```
make test64 2>&1 | tee build/test64.out
awk '/smp64-test passed/ { t = 1 } t && /LD +(clang|lld)/' build/test64.out
grep -l "blk has not answered" build/times-64.log build/aarch64/times.log
```

| Look for | Meaning |
|---|---|
| `test64: all passed` | Every part passed |
| Nothing from the `awk` | No LLVM tool linked in the test phase (after `smp64-test`): only in `test64-shared`, before it |
| Nothing from the `grep` | The disk driver was not stopped as hung during the file-time tests |

Automated: `make test64`.

---

## 118 · A namespace per process: a directory seen where a program chooses

[The entry](journal/118-namespaces.md)

Start TheTaaJ:

```
make run64
```

| Type | You should see |
|---|---|
| `with programs namespace` | `namespace: 38 checks, all passed` |
| `with programs handles` | `handles: 45 checks, all passed`: entry 115's checks, unchanged |
| `ls` | no `ns`, `shadow`, `m` or `ro` left behind |

The same on AArch64 with `make run-aarch64`: `with programs namespace` gives the same line.

On the host:

```
cd kernel/abi && cargo test
```

| Look for | You should see |
|---|---|
| `tests::a_mount_goes_with_the_descriptors` | `ok` |
| the last line | `test result: ok. 35 passed` |

Automated: `make handles64-test aarch64-handles-test`, and `make test64`.

---

## 119 · Rules 1 and 3 of threads.rs, tested - and a panic that a 20-CPU machine swallowed

[The entry](journal/119-thread-rules.md)

`make run64` boots as before; the checks say nothing while they hold. To see them:

| Do | You should see |
|---|---|
| `make test64` | `fault-page@20: ok (kernel read at 0x4000000000: page not present)` among the fault tests, and `test64: all passed` |
| In `kernel/kernel64/src/threads.rs`, change `core::mem::forget(guard);` in `schedule` to `drop(guard);`, then `make smp64-test` | `KERNEL PANIC: panicked at src/threads.rs:...: rule 1 of threads.rs: the lock was released before the switch` in `build/smp64-20.log`. Change it back |
| In `WaitQueue::wake_all`, take the waiters out (`core::mem::take(&mut *self.waiters.lock())`), then `make smp64-test` | `rule 3 of threads.rs: a wake-up took a waiter out of its queue` in the log - with 20 CPUs too. Change it back |

Automated: `make test64`.

---

## 120 · Names from a directory, and a program given one directory

[The entry](journal/120-openat.md)

Start TheTaaJ:

```
make run64
```

| Type | You should see |
|---|---|
| `with programs at` | `at: 30 checks, all passed` |
| `with programs namespace` | `namespace: 38 checks, all passed` (entry 118's) |
| `with programs handles` | `handles: 45 checks, all passed` (entry 115's) |
| `ls` | no `atdir`, `moved`, `box` or `outside` left behind |

The same on AArch64 with `make run-aarch64`: `with programs at` gives the same line.

Automated: `make handles64-test aarch64-handles-test`, and `make test64`.

---

## 121 · Every unsafe with a reason, checked

[The entry](journal/121-unsafe-reasons.md)

From the root of TheTaaJ:

| Do | You should see |
|---|---|
| `make unsafe-check` | `unsafe-check: every unsafe block, impl and public unsafe fn says why` |
| Add `pub fn f(p: *const u8) -> u8 { unsafe { *p } }` to `heap/src/lib.rs`, then `make unsafe-check` | `error: unsafe block missing a safety comment` and the place, and `make` fails. Take it out again |

Automated: `make test64` (its `unsafe-check` part).

---

## 122 · A panic that says where: backtraces in the kernel's own words

[The entry](journal/122-backtrace.md)

`make run64` boots as before: nothing is printed until something goes wrong. To see a backtrace:

| Do | You should see |
|---|---|
| `make fault64-test` | `fault-page: ok`, and in `build/fault64-page.log`, after the registers: `backtrace:`, then `#0 ... kernel64::run_fault_test+0x...` and `#1 ... kernel64::kernel_main+0x...` |
| In `kernel/kernel64/src/threads.rs`, `WaitQueue::wake_all`, take the waiters out (`core::mem::take(&mut *self.waiters.lock())`), then `make smp64-test` | `KERNEL PANIC ... rule 3 of threads.rs ...`, then `in thread "boot" (1)` and a backtrace through `kernel64::selftest::threads` and `kernel64::kernel_main`. Change it back |
| `python3 kernel/kernel64/scripts/fill-symbols.py kernel/kernel64/target/x86_64-unknown-none/release/kernel64` | `SYMBOLS 642 functions` (about that many) |

Automated: `make test64` (`fault64-test` and `aarch64-test` require the backtraces).

---

## 123 · A system-call fuzzer: random calls from programs with nothing

[The entry](journal/123-fuzz.md)

From the root of TheTaaJ, put `fuzz` on the disk `make run64` boots (it is not one of the disk's usual programs), then boot:

```
make run-disk
tools/tfstool-rs/target/release/tfstool put build/taaj-disk.img fuzz user/target/x86_64-unknown-none/release/fuzz
make run64
```

Then:

| Type | You should see |
|---|---|
| `with programs fuzz 20 2000` | `fuzz: 20 children, 2000 calls each, seeds 1 to 20`, then after some seconds `fuzz: 18 made all their calls, 2 were killed for breaking a rule, ...` (about the same numbers each time with the same seed) and `fuzz: done - 20 programs with no handles, ... the kernel still here` |
| `echo still here` | `still here` |
| `with programs fuzz 5 2000 random` | Different seeds, and the same `done` line |
| `fuzz` | `fuzz: it starts programs: run it as `with programs fuzz`` |

Automated: `make test64` (`fuzz64-test`, `aarch64-fuzz-test`).

---

## 124 · Priorities and affinity: who runs first, and where

[The entry](journal/124-priorities.md)

```
make run64
```

| Type | You should see |
|---|---|
| `cprimes 24000000 &` four times, then type at the prompt | The letters appear at once: the shell and the keyboard driver run before the busy programs |
| `ps` | The four `cprimes` with growing CPU times |

```
make schedbench64-test
```

| Look for | You should see |
|---|---|
| `same, two at nice 10: CPU each (nice)` | With 1 and 2 CPUs: about 1000 (1 CPU) or 2000 ms (2 CPUs) for each at nice 0, and 0 ms for each at nice 10 |
| `2 threads pinned to CPU 0 / free: CPU` | About 1000 ms pinned, 2000 free |
| `wake, every CPU busy at nice 10` | A median of a few microseconds; at nice 0, milliseconds |
| `schedbench64-test passed` | |

```
make boot64-test
```

| Look for | Meaning |
|---|---|
| `library: 135 checks, all passed` | J80's calls, with the rest |

Automated: `make test64`

---

## 125 · A merge script, after a merge that went half wrong

[The entry](journal/125-merge-script.md)

From a session's tree, on an item's branch that is ready (tested, the user's yes):

| Do | You should see |
|---|---|
| `python3 tools/merge-item.py` | `merge-item: usage: merge-item.py "README ROW" (the row's text)` |
| `python3 tools/merge-item.py "What the item did"` | `merge-item: entry N`, `TheKernel's main is ...` (if it changed TheKernel), `TheTaaJ's main is ...`, `entry N merged: ...` |
| The same, after another session merged first | `merge-item: TheKernel's push was refused ...` or `TheTaaJ's push was refused ...`, and the trees as they were |

Automated: `make test64` does not run it; `sh tools/merge-item-test.sh SCRATCH` tests it, without touching the server.

---

## 126 · /tmp in memory

[The entry](journal/126-tmp.md)

Start TheTaaJ:

```
make run64
```

| Type | You should see |
|---|---|
| `with programs tmptest` | `tmp: 11 checks, all passed` |
| `echo hi > /tmp/x` then `ls /tmp` | `x` (and `a`, which `tmptest` leaves there) |
| `ls /` | `tmp/` among the directories |
| reboot, then `ls /tmp` | empty: nothing in `/tmp` survives |

The same on AArch64 with `make run-aarch64`: `with programs tmptest` gives the same line.

Automated: `make handles64-test aarch64-handles-test`, and `make test64`.

---

## 127 · /dev

[The entry](journal/127-dev.md)

Start TheTaaJ:

```
make run64
```

| Type | You should see |
|---|---|
| `with programs devtest` | `dev: 24 checks, all passed` |
| `echo hi > /dev/null` | nothing printed |
| `ls /dev` | `full`, `null`, `random`, `urandom`, `zero` |
| `ls /` | `dev/` among the directories |

The same on AArch64 with `make run-aarch64`: `with programs devtest` gives the same line.

Automated: `cargo test` in `fileserver`, `make handles64-test aarch64-handles-test`, and `make test64`.

---

## 128 · Timers finer than a tick: one-shot timers, sorted sleepers, and late interrupts

[The entry](journal/128-timers.md)

```
make run64
```

| Type | You should see |
|---|---|
| `with files clib` | Among the checks: `clib: nanosleep(1 ms) took 1... us at least, of twenty` (about a millisecond, not ten), `clib: setitimer every 5 ms rang 12 times in 60 ms` (about twelve), and `library: 156 checks, all passed` |

```
make smp64-test
```

| Look for | You should see |
|---|---|
| `[selftest] late interrupts` in `build/smp64-*.out` | `35 ms without any, then 1 came; the tick count moved on by 3` (or 4): the time kept, however late the interrupt |

Automated: `make test64`

---

## 129 · A run queue per CPU (part 1): where a thread waits, and who takes it

[The entry](journal/129-run-queues.md)

```
make schedbench64-test
```

| Look for | You should see |
|---|---|
| `4 busy programs, 2 s: CPU each` | On 2 CPUs about 1000 ms each, all four - not three at about 830 and one at 1500 |
| `schedbench64-test passed` | |

Automated: `make test64`

---

## 130 · A child takes its parent's nice

[The entry](journal/130-nice-inherit.md)

```
make schedbench64-test
```

| Look for | You should see |
|---|---|
| `schedbench: inherit:` | `a child of a program at nice 7 runs at nice 7` |

Automated: `make test64`

---

## 131 · One commit per merge: the README row's commits written in the merge itself

[The entry](journal/131-one-merge-commit.md)

From a session's tree:

| Do | You should see |
|---|---|
| `sh tools/merge-item-test.sh /tmp/mit` | A and D `exit 0`; `second commits: 0`; `the row's commit ... is in main: yes`; B and C stopped as before |

Automated: not part of `make test64` - it is the merge script's own test.

---

## 132 · The work list split: the rules in one file, the items a file per era, rows merged one at a time

[The entry](journal/132-work-list-split.md)

In a session's tree:

| Do | You should see |
|---|---|
| `wc -l docs/who-does-what.md docs/items/*.md` | The hub about 173 lines; an era file 15 to 51 |
| `python3 tools/lanes-check.py` | `every open item is in one lane` |
| Two branches marking two neighbouring items done, merged | No conflict (with the driver set up: `git config --get merge.rows.driver`) |
| A branch from before the split: `git merge origin/main`, then `python3 tools/work-list-move.py` | `changed docs/items/...`, `every change made`; `git diff --cached` shows the rows in their era files |

Automated: not part of `make test64`; `merge-item-test.sh` covers the merge script on it.

---

## 133 · A clean build from a fresh clone, in a container, with one command

[The entry](journal/133-clean-build.md)

From any directory (it needs `uidmap`, `curl`, `gpgv`, and a range in `/etc/subuid`; about 35 minutes):

| Do | You should see |
|---|---|
| `sh tools/clean-build.sh` | `ubuntu-base-24.04.5-base-amd64.tar.gz: signature and checksum good`, then after about 35 minutes `test64: all passed` and `a fresh clone of main builds and passes on a clean Ubuntu 24.04` |
| `ls ~/.cache/taaj-clean-build/logs` | The run's log; `grep "LLVM:\|QEMU:" it` shows `18.1.3` and `-accel kvm` |

Automated: not part of `make test64` - it runs `make test64` itself, in the clean machine.

---

## 134 · Miri over the host tests: undefined behaviour in three simulators

[The entry](journal/134-miri.md)

From the root of TheTaaJ (the first run installs the nightly; then 20 to 30 minutes):

| Do | You should see |
|---|---|
| `make miri` | A table: the eight crates with `unsafe` and `ok. N passed; 0 failed; M ignored`, the others `skipped: no unsafe` |
| In `usb/src/tests/mod.rs`, `start`, hand the driver a misaligned base: `(s.memory.base().wrapping_add(1), s.memory.len() - 1)`; then `cd usb && cargo test` | The tests that start the controller (23 of 25) panic: `DMA memory must be aligned to 8 bytes` - the check `Dma::new` now makes. Put it back |

Automated: not part of `make test64`; `make miri` is a night job.

---

## 135 · Night tests: develop by day, run the full test at night

[The entry](journal/135-night-test.md)

From a session's tree (`~/Projects/TheTaaJ-ci`, say), with a queue in `~/.cache/taaj-night/queue`:

| Do | You should see |
|---|---|
| `NIGHT_TEST=true python3 tools/night-test.py` | `night-test: BRANCH on main` for each, and a report table, every branch **passed** (nothing is pushed) |
| `python3 tools/night-test.py` | The same with `make test64`, about 7 minutes a branch on TheJat-WSL; the report in `~/.cache/taaj-night/reports/` |

Automated: not part of `make test64` - it runs `make test64` itself.

## Files

- `tools/night-test.py`: the runner.
- `Makefile`: `unsafe-check: user64 user-aarch64`.

---

## 136 · Our own CI: every branch of ours tested, the result beside it on GitHub; night tests that wait for the fix

[The entry](journal/136-ci.md)

From a session's tree (`~/Projects/TheTaaJ-ci`, say), logged in with `gh`:

| Do | You should see |
|---|---|
| `NIGHT_TEST=true python3 tools/night-test.py --all` | A report headed `CI`: `main`, then each branch `main` does not contain - passed, or `does not merge`; nothing posted |
| `TAAJ_MACHINE=TheJat-WSL python3 tools/night-test.py --all` | `make test64` on each; on GitHub, each branch's newest commit shows `TheJat-WSL test64` - success or failure; a second run right after tests nothing |

And for part two, the wait for a fix:

From a session's tree, with a queue of stacked branches:

| Do | You should see |
|---|---|
| `NIGHT_TEST="sh -c 'exit 1' -" python3 tools/night-test.py --wait 1` | The first branch FAILED, `waiting for a fix (up to 1 min)`, then `no fix pushed for 1 min`, and the branches after it `not run` |
| `python3 tools/night-test.py --wait 60`, a branch failing; push a fix to it | Within a minute `BRANCH on ... (try 2)`; when it passes, the next branch starts |

Automated: not part of `make test64` - it runs `make test64` itself.

---

## 137 · Coverage of the host tests, and a floor that only rises; make test64 reports every failure, make test64-again runs only those

[The entry](journal/137-coverage.md)

From a session's tree, with rustup (the first run installs `llvm-tools` for Rust 1.100.0):

| Do | You should see |
|---|---|
| `make coverage` | A table of 17 crates - lines, functions, lines counted, floor - and `coverage: every crate at or above its floor`, in about 20 seconds |
| Set a crate's floor in `tools/coverage-floor` above its number, `python3 tools/coverage.py CRATE` | `BELOW ITS FLOOR` and `coverage: FAILED`, exit 1; put the floor back |

And for part two, `make test64-again`:

In a session's tree, after a `make test64`:

| Do | You should see |
|---|---|
| `make test64` with a part failing | Every other part still run, then `test64: FAILED: PART - after fixing, make test64-again runs only these`; `cat build/test64-failed` lists it |
| `make test64-again` | `test64-again: PART`, the shared builds, only that part, and `test64: all passed` once it does |
| `make test64-again` again | `test64-again: nothing failed in the last make test64` |

Automated: a part of `make test64` (`coverage`); part two is `make test64` itself.

---

## 138 · make test64 no longer rebuilds what has not changed: 51 s to 17 s

[The entry](journal/138-no-rebuild.md)

In a session's tree:

| Do | You should see |
|---|---|
| `make test64-shared` twice | The second: `libc.a is up to date`, `libc.a (AArch64) is up to date`, `tcc (x86_64) is up to date`, `tcc (aarch64) is up to date`, no `LD` lines, about 17 s on TheJat-WSL |
| `touch libc/c/stdio.c`, `make libc64` | `CC libc/c/...` and thin-archive again; `stat build/c/libc.a` shows its old time |

Automated: `make test64` runs it first.

---

## 139 · Stacks kept stacked, merges rehearsed by day, and the night runner merges what passed

[The entry](journal/139-merge-tools.md)

From a session's tree:

| Do | You should see |
|---|---|
| `sh tools/merge-rehearsal.sh` | A row per queued branch, `passed`, then `merged: merge-item: entry N merged`; at the end `N of N merged; second commits 0; unnumbered entries on main 0` |
| `python3 tools/restack.py --check` | `stacked` for every branch, or what each would take in |
| `TAAJ_SESSION=TheJat-WSL/ci python3 tools/night-test.py --wait 60 --merge` | The night: each branch tested, `merged`, the next on `main` |

Automated: not part of `make test64`.

---

## 140 · The first night: nine items tested and merged, and what it found

[The entry](journal/140-night-2026-11-27.md)

From a session's tree, on a branch not in the queue:

| Do | You should see |
|---|---|
| `python3 tools/night-test.py --merge QUEUE` with a queued branch checked out in another tree | `night-test: --merge, but these queued branches are checked out in other trees:` and the branch and tree; exit 1; nothing tested |
| `sh tools/merge-rehearsal.sh` | Each queued branch `passed`, then `merged`; `N of N merged` |

Automated: not part of `make test64`.

---

## 141 · Other sessions' finished branches in the night queue

[The entry](journal/141-queue-sessions.md)

| Do | You should see |
|---|---|
| A queue line `BRANCH session=MaK-WSL/LANE`, `sh tools/merge-rehearsal.sh` | `BRANCH ... merged`; in the sandbox's main, the README row ends `(MaK-WSL/LANE, merged after its night test)` |

Automated: not part of `make test64`.

---

## 142 · Stage 2 on the host: tests for the ISO reader, the ELF loader and the page tables

[The entry](journal/142-stage2-tests.md)

```
make stage2-test
```

| Look for | You should see |
|---|---|
| `stage2 host tests:` | `152 checks, 0 failed` |
| `stage2-test passed` | |

On their own, without TheTaaJ's build (no real ISO or kernel: their checks are skipped and say so):

```
make -C bootloader test
```

| Look for | You should see |
|---|---|
| `iso: no real ISO given, its checks skipped` | |
| `stage2 host tests:` | `142 checks, 0 failed` |

Automated: `make test64`

---

## 143 · A fast BIOS read: sixteen sectors per trip to real mode

[The entry](journal/143-fast-bios-read.md)

```
tools/boot-time.sh build/image64.iso tcg
```

| Look for | You should see |
|---|---|
| `boot-time (tcg): median` | About half of what the same command gives on the ISO of `main` before this change |

```
make stage2-test
```

| Look for | You should see |
|---|---|
| `stage2 host tests:` | `167 checks, 0 failed` (with the build's ISO and kernel) |

Automated: `make test64`

---

## 144 · Boot time, measured and cut: the loader was copying a byte at a time and talking to the screen

[The entry](journal/144-boot-time.md)

```
python3 -I tools/boot-timeline.py build/image64.iso --accel tcg
```

| Look for | You should see |
|---|---|
| `[stage2] started` ... `Hello from TheTaaJ!` | Each of the loader's steps with its time; the kernel's first line well under a second after `[stage2] started` |
| `tcg:` | The whole boot to the shell, in seconds |

```
make run64
```

| Do | You should see |
|---|---|
| Watch the screen while it boots | Stage 2's few lines - the mount, the kernel loading - not a scroll of file names |

Automated: `make test64`

---

## 145 · Using TheTaaJ: a page for the people who run it

[The entry](journal/145-using-taaj.md)

```
make run64
```

| Do | You should see |
|---|---|
| Follow `docs/using-taaj.md` from the top | Each command doing what the page says |

Automated: none - a document. `make test64` checks the commands it shows, among much else.

---

## 146 · A kernel of any size: the 3 MiB wall is gone

[The entry](journal/146-any-size-kernel.md)

```
make big64-test
```

| Look for | You should see |
|---|---|
| `[test] big image:` | `the kernel ends at 0x69c000, above 3 MiB; 4096 KiB of it ... is byte for byte what was built`, in both the BIOS and the UEFI log |
| `ramdisk` (BIOS log) | `0x2000 bytes at 0x69c000` - on the page after the kernel |
| `big64-test passed` | |

```
make stage2-test
```

| Look for | You should see |
|---|---|
| `stage2 host tests:` | `181 checks, 0 failed` |

Automated: `make test64`

---

## 147 · The desktop benchmark: what a frame costs, and how long a key takes to show

[The entry](journal/147-desktop-bench.md)

```
make run64
```

| Type | You should see |
|---|---|
| `display bench` | `[display] one composition of the 1024x768 screen: median ... us` and `[display] dragging a window a pixel at a time: 200 frames in ... ms, ... frames/s` in the log; on the screen, the terminal slides right and back |
| `display keys 5`, then `abcde` | `[display] key to screen: timing the next 5 keys`, then `[display] key to screen: 5 keys, median ... us, worst ... us` |
| `display keys 0` | `usage: display keys COUNT (1 to 200)` |

Automated: `make deskbench64-test` (part of `make test64`)

---

## 148 · The night tree builds TheBootloader from nothing when its commit changes

[The entry](journal/148-bootloader-fresh.md)

| Do | You should see |
|---|---|
| A night queue with two branches pointing at different TheBootloader commits, the second changing an `.inc` | The second builds TheBootloader from nothing and passes |

Automated: not part of `make test64`.

---

## 149 · The night, faster and fairer: parts ordered by their times, a retry before a failure, --from, and the rehearsal's toolchain link

[The entry](journal/149-night-speed.md)

| Do | You should see |
|---|---|
| `make test64` twice | The second run's parts given longest first; `test64: the longest parts (s): ...` at the end; `build/test64-times` |
| A night where a part fails once and passes again | `passed on a retry of PART (failed once: flaky?)` in the report |
| `night-test.py --from BRANCH` | The branches before it `passed over`; those on main `on main already` |
| `sh tools/merge-rehearsal.sh` | `toolchain/i686` in the sandbox's trees |

Automated: not part of `make test64`.

---

## 150 · The second night: MaK-WSL's finished branches through TheJat-WSL's queue

[The entry](journal/150-night-2.md)

| Do | You should see |
|---|---|
| `git log --oneline origin/main` | entries 141 to 148, one commit each |
| The night's reports, `~/.cache/taaj-night/reports/` | two: the first pass and the second |

Automated: not part of `make test64`.

---

## 151 · Keys, not only bytes: a window is told when Shift goes down

[The entry](journal/151-key-events.md)

```
make run64
```

| Type | You should see |
|---|---|
| `counter &` | counter's window, with the focus |
| Press and release Shift alone | In the log: `[counter] key code 42 down (modifiers 1)`, then `[counter] key code 42 up (modifiers 0)` |
| Press and release Control alone | `[counter] key code 29 down (modifiers 2)`, then `up (modifiers 0)` |
| Type `a` | `[counter] key a` (the byte, as before), and `key code 30 down` and `up` |

Automated: `make gui64-test`, `make aarch64-gui-test` (both part of `make test64`)

---

## 152 · The scroll wheel, and two more buttons

[The entry](journal/152-wheel.md)

```
make run64
```

| Do | You should see |
|---|---|
| Watch the log as it boots | `[kbd] PS/2 keyboard ready ...; the mouse too, with a wheel and five buttons` |
| `counter &`, then turn the mouse's wheel over its window | `[counter] wheel 1 at (...)` for each click up, `wheel -1` down |
| Turn it over the terminal | Nothing: the terminal has nothing to scroll yet |

Automated: `make gui64-test`, `make aarch64-gui-test` (both part of `make test64`)

---

## 153 · A lock per CPU's run queue: the switch stops waiting for the other CPUs

[The entry](journal/153-cpu-locks.md)

```
make schedbench64-test
```

| Look for | You should see |
|---|---|
| `yield (a switch)` | On 2 and 4 CPUs about 300-500 ns - about half of the 1-CPU number, where before K193 it was more |
| `4 busy programs, 2 s: CPU each` | On 2 CPUs about 1000 ms each, all four |
| `wake, every CPU busy at nice 0: median/worst` | On 4 CPUs a median of a few ms - not about 15 000 us (bug 6) |
| `schedbench64-test passed` | |

On the host, the policy's tests, CPUs at once among them:

```
cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu sched::
```

| Look for | You should see |
|---|---|
| `test result:` | `ok. 47 passed; 0 failed` |

Automated: `make test64`

---

## 154 · TheBootloader rebuilds what an edited include file touches

[The entry](journal/154-bootloader-deps.md)

```
make build-bootloader
touch bootloader/headers/boot/stage2/asm_includes/datastructure.inc
make build-bootloader
```

| Look for | You should see |
|---|---|
| The second build | `Assembling stage2.asm`, then `Linking .../stage2.bin` - and no other file assembled or compiled |
| `make build-bootloader` once more, nothing touched | nothing assembled, compiled or linked |

Automated: `make test64` builds TheBootloader; the replay above is by hand.

---

## 155 · The third night: four branches, four passes, and the first parts ordered by their times

[The entry](journal/155-night-3.md)

| Do | You should see |
|---|---|
| `cat ../TheTaaJ-night/build/test64-times` | Each part's seconds in the last run, longest first |

Automated: not part of `make test64`.

---

## 156 · No flaky tests, part one: the q35's power test fixed, the TCP test's packets kept, and a race hunt night after night

[The entry](journal/156-no-flaky.md)

| Do | You should see |
|---|---|
| `make power64-test` | `power64-test passed`; in `build/power64.log.q35-off`, the give-up line before `poweroff` |
| `make tcp64-test`, then `python3 kernel/kernel64/scripts/tcp-resets.py build/tcp64.log.pcap` | The test passes; the script prints nothing |
| `ONLY=power64-test tools/race-hunt.sh 2`, twice | Rounds 1-2, then 3-4; `build/race-hunt/tally.txt` says 4 rounds |
| `night-test.py --hunt 10` | After the queue, "The race hunt (J95)" in the report, with the night's rounds and the tally |

Automated: `power64-test`, `tcp64-test` and `aarch64-tcp-test` are parts of `make test64`; the hunt is not.

---

## 157 · Real keys: one keyboard, its layout and its repeat, in the display

[The entry](journal/157-real-keys.md)

```
make run64
```

| Type | You should see |
|---|---|
| Hold a letter key | It types once, then after half a second repeats steadily, about 25 a second |
| `display layout` | `usage: display layout NAME - the layouts: us dvorak` |
| `display layout dvorak`, then type on the keys labelled `dijs h.soav` | The line reads `echo dvorak`; Enter prints `dvorak` |
| On the keys labelled `hg;rpat patsfk f;`, then Enter | `display: keyboard layout us`: the keys type as labelled again |

Automated: `make gui64-test`, `make aarch64-gui-test`, `make test64`

---

## 158 · The fourth night: two branches merged, and the race hunt's first ten rounds, all passed

[The entry](journal/158-night-4.md)

| Do | You should see |
|---|---|
| `cat ../TheTaaJ-night/build/race-hunt/tally.txt` | `race-hunt: 10 rounds in all`, and no part failed |

Automated: not part of `make test64`.

---

## 159 · The two longest parts split into twelve, and the race hunt measured

[The entry](journal/159-split-long-parts.md)

| Do | You should see |
|---|---|
| `make -j12 fault64-test e1000-64-test` | Eight `fault-...: ok` lines and four `e1000-64-...-test passed`, then `e1000-64-test passed`, in about a minute |
| `make test64` | The twelve new parts among the others; `build/test64-times` has their seconds |
| `ONLY=fault64-nx-test tools/race-hunt.sh 1` | `build/race-hunt/round-N.times`; a `longest:` line in the summary |

Automated: the twelve parts are parts of `make test64`.

---

## 160 · Drivers killed mid-I/O: the system recovers, and nothing acknowledged is lost

[The entry](journal/160-kill-drivers.md)

```
make kill64-test
```

| Look for | You should see |
|---|---|
| `blk:`, `ahci:`, `nvme:`, `usb:` | `killed mid-write 3 times and restarted; 36 writes acked, 3 tried again; all on the disk as written` |
| `net:` | `nic killed mid-send and restarted while a download was under way; it and the next arrived whole (1048576 bytes each)` |
| `kill64-test passed` | |

By hand, in `make run64` with a disk: `disk crash 5`, then `with files killcheck write x 10` - one write fails, is tried again, and all ten are acked; `with files killcheck check x 10` says all as written.

Automated: `make kill64-test`, `make test64`

---

## 161 · The fifth night: the split parts merged, a 20-CPU boot that held up the others, and race-hunt rounds 11 to 20

[The entry](journal/161-night-5.md)

| Do | You should see |
|---|---|
| `make fault64-page-20-test` | `fault-page-20: ok` in a few seconds |
| A race-hunt round | `fault64-page-20-test` a few seconds in `round-N.times` |

Automated: the fault parts are parts of `make test64`.

---

## 162 · Fuzzing the parsers on the host: nine targets, LLVM's libFuzzer, and two bugs in the first minute

[The entry](journal/162-fuzzing.md)

| Do | You should see |
|---|---|
| `tools/fuzz.sh run 20 elf` | `fuzz: elf: 20 s, cov: ...` over 100, `crashes 0` |
| `tools/fuzz.sh run 30 usb_descriptors` | `crashes` many, and one place: `usb/src/descriptor.rs:135:45: index out of bounds` (until K197 is fixed) |
| `make fuzz FUZZ_SECONDS=10` | Each of the nine targets, its edges and corpus |

Automated: not part of `make test64`.

---

## 163 · The system log: the kernel's ring, logd, and a `log` command

[The entry](journal/163-log-service.md)

| Do | You should see |
|---|---|
| Boot with a disk, then `log` | The last 20 lines: date, writer, level, text |
| `log -l warn` after F12 (the keyboard driver crashes) | `init ... kbd ended ... - restarting it` as `warn` |
| `log -s kernel -n 5` | The kernel's last five lines |
| `poweroff`, boot again, `log -a -s logd` | `--- the system started ---` once for each boot |

Automated: `make log64-test` (part of `make test64`).

---

## 164 · The crash record: a kernel's last words, found by the next boot

[The entry](journal/164-crash-record.md)

| Do | You should see |
|---|---|
| `make crash64-test` | `crash64-test passed`; in `build/crash64.log`, the panic, `[test] resetting...`, then `[kernel] the boot before this one stopped: ...` and the `crash` lines from `log -s crash` |
| After any panic, a warm reset (QEMU: `system_reset` in the monitor), then `log -s crash` | The last boot's last words, `crit` |

Automated: `make crash64-test` (part of `make test64`).

---

## 165 · A crash report per program

[The entry](journal/165-crash-report.md)

| Do | You should see |
|---|---|
| Boot, then `ls /var/log/crashes` | A report for each program the self-test made break a rule |
| `log -s peek` | Its report as `error` lines: what it did, its registers, its stack, its memory |
| `cat /var/log/crashes/latest` | The newest report, with the last lines its program printed |

Automated: `make log64-test` (part of `make test64`).

---

## 166 · The sixth night: five branches merged, the 20-CPU boot fixed, and the first retry's finding

[The entry](journal/166-night-6.md)

| Do | You should see |
|---|---|
| `make boot64-uefi-test` | `disk check: all 9 checks passed`, with logd writing the system log meanwhile |

Automated: `boot64-test` and `boot64-uefi-test` (part of `make test64`).

---

## 167 · top

[The entry](journal/167-top.md)

| Do | You should see |
|---|---|
| `forever spin &`, then `top` | `forever` first, near 100%; Ctrl+C ends `top` (and `jobs` and `kill` the `forever` job) |
| `top -n 1 -d 2` | One frame, its CPU% over two seconds |

Automated: `make top64-test` (part of `make test64`).

---

## 168 · Tracing: what the kernel does, on every CPU, as it does it

[The entry](journal/168-tracing.md)

| Do | You should see |
|---|---|
| `trace` | One second: every kind counted, by CPU and by process, and the last 20 events |
| `trace -s 2 &`, then `ls` | `ls` among the processes; sends and receives with `fs` |
| Two `trace` at once | The second says tracing is on already |

Automated: `make trace64-test` (part of `make test64`).

---

## 169 · A profiler: where the CPUs spend their time

[The entry](journal/169-profiler.md)

| Do | You should see |
|---|---|
| `forever spin &`, then `profile` | `forever` about half the time on two CPUs, at one or two addresses; `kernel64::threads::idle_loop` the other half |
| `profile -s 10 -n 30` | Ten seconds, the 30 busiest places |

Automated: `make profile64-test` (part of `make test64`).

---

## 170 · A debugger: stop a program, read its registers and memory, catch it at a breakpoint

[The entry](journal/170-debugger.md)

| Do | You should see |
|---|---|
| `debug forever spin`, then `stop`, `regs` | Where it is, its registers |
| `break pc`, `cont`, `wait` | Stopped at the breakpoint |
| `cont`, then `quit` | It goes on past it; then it ends |

Automated: `make debug64-test` (part of `make test64`).

---

## 171 · Every device handed out the same way

[The entry](journal/171-devices-alike.md)

```
make boot64-test ahci64-test nvme64-test usb64-test e1000-64-test aarch64-test
```

| Look for | You should see |
|---|---|
| `[pci] N of N functions handed to init` | every function on the bus, each with a device handle |
| `[ahci] ... (BAR 5), 132 KiB DMA ..., MSI` | the driver's own choice of BAR and interrupt |
| `[nvme] ... +0x2000 (BAR 0) ... MSI-X` | the BAR short of the MSI-X table |
| `[virtio] 0xa003e00: interrupt 79 set up for its driver` | on AArch64, the line set up when blk asks |

Automated: `make test64`

---

## 172 · Bus mastering tied to a handle

[The entry](journal/172-bus-master.md)

```
make kill64-test
```

| Look for | You should see |
|---|---|
| `build/kill64.log.blk` | `bus mastering off - its driver's last handle for it closed` after each `[init] blk ended with code -1000`, and `bus mastering on, for its driver` before each new `[blk] ... virtio disk at` |

Automated: `make kill64-test`, `make test64`

---

## 173 · Whose handles: `ps` shows them, and the boot tests print both tables

[The entry](journal/173-ps-handles.md)

```
make aarch64-keys-test
```

| Look for | You should see |
|---|---|
| `build/aarch64/keys.log`, after `ps` | a HANDLES column, a count for each process |
| `build/aarch64/keys.log.out`, if the totals differ | `the first ps:` and `the last ps:`, each table whole |

Automated: `make test64`

---

## 174 · The kill test's deaths at fixed places again

[The entry](journal/174-kill-points.md)

```
make kill64-test
```

| Look for | You should see |
|---|---|
| `build/kill64.log.blk` (and `.ahci`, `.nvme`, `.usb`) | `dying mid-write, as asked: 4 of 8 sectors from sector 0 written`, and the same from sector 8 |

By hand, in `make run64` with a disk: `disk crash at 0`, then `with files killcheck write x 3` - the driver dies in the first commit's write to sector 0, init restarts it, and killcheck tries that file again and has all three acked.

Automated: `make kill64-test`, `make test64`

---

## 175 · The terminal, a program of its own

[The entry](journal/175-display-split.md)

```
make boot64-test
```

| Look for | You should see |
|---|---|
| `build/serial64.log` | `[term] console 81x31, in window 1` |
| | after `display stall 6`: `[term] the display was replaced: 31 lines shown again in window 1` |
| | after `display crash terminal`: `[term] asked to crash`, `[init] term ended with code -2 - restarting it`, `[term] the text on the screen was kept: 30 lines shown again` |

By hand, in `make run64`: type `display crash terminal` - the terminal's window goes for a moment and comes back with the same text, and the prompt takes keys again.

Automated: `make boot64-test`, `make gui64-test`, `make test64`

---

## 176 · The terminal's own channel, and its size

[The entry](journal/176-terminal-channel.md)

```
make boot64-test
```

| Look for | You should see |
|---|---|
| `build/serial64.log` | after `stty size`: `31 81` (1024x768) |
| `build/aarch64/keys.log` | after `stty size`: `24 80` |

By hand, in `make run64`: `stty size`.

Automated: `make boot64-test`, `make aarch64-keys-test`, `make test64`

---

## 177 · Keys held, not dropped

[The entry](journal/177-held-keys.md)

```
make boot64-test
```

| Look for | You should see |
|---|---|
| `build/serial64.log` | `[display] asked not to listen: reading nothing for 300 ticks`, `[display] listening again`, then `abcdefghijklmnopqrstuvwxyzabcd` on a line of its own |
| | no `keys dropped` |

By hand, in `make run64`: `display deaf 5`, and type a long line at once - it shows up whole when the 5 s are over.

Automated: `make boot64-test`, `make aarch64-keys-test`, `make test64`

---

## 178 · Copy and paste

[The entry](journal/178-clipboard.md)

```
make gui64-test
```

| Look for | You should see |
|---|---|
| `build/gui64.log` | `[counter] copied "clicks: 2"`, `[display] copied 9 bytes from window 2 "counter"`, `[display] pasted 9 bytes into window 1`, `[shell] line: "echo clicks: 2"` |
| | `[term] copied 7 bytes`, `[shell] line: "echo Welcome"` |

By hand, in `make run64`: drag across text in the terminal, Ctrl+Shift+C; type `echo ` and Ctrl+Shift+V, Enter.

Automated: `make gui64-test`, `make aarch64-gui-test`, `make test64`

---

## 179 · Channels counted while the log is being written

[The entry](journal/179-ps-log-write.md)

```
make aarch64-keys-test
```

| Look for | You should see |
|---|---|
| its output | nothing about channels - or, now and then, `check-boot: the channels differ by a log write on its way at ...` |

Automated: `make boot64-test`, `make aarch64-keys-test`, `make test64`

---

## 180 · virtio's modern interface

[The entry](journal/180-virtio-modern.md)

```
make virtio-modern64-test
```

| Look for | You should see |
|---|---|
| `build/modern64.log` | `[blk] virtio disk at ..., the modern interface: ...` and `[nic] virtio network card at ..., the modern interface: ...` |
| `build/aarch64/modern.log` | the same, at `0x...` places |

By hand, with `make run64`'s QEMU line: `-device virtio-blk-pci,disable-legacy=on,...`.

Automated: `make virtio-modern64-test`, `make test64`

---

## 181 · Waking a thread on another CPU under KVM: measured, not fixed

[The entry](journal/181-kvm-wake.md)

```
make schedbench64-test
```

| Look for | You should see |
|---|---|
| `build/schedbench64.log.2.text` | `schedbench: wake median N us, ...` - on MaK-WSL tonight, 21 to 39 |

Automated: `make schedbench64-test`

---

## 182 · The night of 2026-11-29

[The entry](journal/182-night-2026-11-29.md)

| Do | You should see |
|---|---|
| The night's report, `~/.cache/taaj-night/reports/` | each branch tested with the TheKernel commit its tree points at |

Automated: the night test itself (`tools/night-test.py`).

---

## 183 · The seventh night: five branches merged, and logd's writes caught by a leak check

[The entry](journal/183-night-7.md)

| Do | You should see |
|---|---|
| `ps`, then programs that end, then `ps` | The same processes, threads and channels, with logd writing the log meanwhile |

Automated: `aarch64-keys-test`, `boot64-test` (part of `make test64`).

---

## 184 · A gdb stub: gdb debugging the kernel through a serial line

[The entry](journal/184-gdb-stub.md)

| Do | You should see |
|---|---|
| `make gdb64-test` | `gdb64-test passed`; gdb's session in `build/gdb64.log.gdb` |
| A `gdb-stub` kernel in QEMU with `-serial tcp:127.0.0.1:1234,server=on,wait=off` as the second serial port; `gdb kernel64 -ex 'target remote :1234'` | Stopped in `wait_at_boot`; `bt`, `break`, `continue`, `detach` |

Automated: `make gdb64-test` (part of `make test64`).

---

## 185 · SMEP, SMAP and PAN: the kernel cannot run or touch a program's memory by mistake

[The entry](journal/185-smep-smap-pan.md)

| Do | You should see |
|---|---|
| `make run64` on a CPU with SMEP and SMAP (QEMU `-cpu max`; an Intel CPU from Broadwell, 2014, or an AMD one from Zen, 2017, on) | `[memory] SMEP and SMAP on: ...` |
| `make fault64-smep-test fault64-smap-test` | `fault-smep: ok (kernel instruction fetch at 0x1000000000: protection violation)`, and `fault-smap`'s read |

Automated: `make protect64-test`, `make fault64-smep-test`, `make fault64-smap-test` (all part of `make test64`).

---

## 186 · The IPC benchmark: what a message costs, and where the time goes on two CPUs

[The entry](journal/186-ipc-benchmark.md)

| Do | You should see |
|---|---|
| `with programs ipcbench all`, with `ipcbench` put on the disk (`tfstool put DISK ipcbench user/target/x86_64-unknown-none/release/ipcbench`) | Four measurements and `done in ... ms` |
| `make ipcbench64-test` | The table, for 1 and 2 CPUs, a PC and AArch64 |

Automated: `make ipcbench64-test` (part of `make test64`).

---

## 187 · Programs in /bin

[The entry](journal/187-bin.md)

Start TheTaaJ:

```
make run64
```

| Type | You should see |
|---|---|
| `ls /` | `bin/` among the directories, and no programs |
| `ls /bin` | `cat`, `ls`, `edit`, `tcc`, `chello`, `sh` and the rest |
| `ls` and `chello` | they run as before: found in `/bin` |

On a disk from before this change, the first `make run64` moves the programs. Your own files in the root stay.

The same on AArch64 with `make run-aarch64`.

Automated: `make boot64-test`, and `make test64`.

## Taken over by TheJat-WSL (2026-11-28)

TheJat-VM became unavailable, and the user moved its lanes to TheJat-WSL. TheJat-WSL/files took this branch as it was - written, its quick checks run, "untested: test64 waits for the night" - and:

- **merged in the queue of the day** (`night-7`, K198, K84, K60, and main with them: entries 141 to 175), so that it merges after them at night. The one conflict was the boot test's expectations in the `Makefile`: the root's count stays 4 (the programs those branches added - `log`, `top`, `trace`, `profile`, `debug` - go in `/bin` like the rest), the root has `var/` too (K136's log), so **6 directories**, and the shell's names include `trace trace.symbols` (K139, K140);
- **`taaj::start`** (K60's, which `debug` and `ipcbench` start programs with) now looks for `/NAME`, then `/bin/NAME`, as the shell and libc do: `debug forever` found no `/forever` any more;
- **checked:** `boot64-test`, `boot64-uefi-test`, `aarch64-keys-test`, `debug64-test`, `log64-test`, `kill64-test`, `crash64-test`, `top64-test`, `tcc64-test`, `aarch64-tcc-test`, `stick64-test`, `ipcbench64-test` - every part that reads programs from a disk. The full `make test64` is for the night.

`j66-proc` (J66, `/proc`), TheJat-VM's next, stands on this branch; it is TheJat-WSL/files' next too.

---

## 188 · /proc

[The entry](journal/188-proc.md)

Start TheTaaJ:

```
make run64
```

| Type | You should see |
|---|---|
| `cat /proc/uptime` | two numbers, like `18.67 1.93` |
| `cat /proc/meminfo` | `MemTotal`, `MemFree`, `HeapUsed`, `HeapTotal` |
| `ls /proc` | the processes' numbers as directories, then `cpuinfo meminfo stat uptime` |
| `ps`, then `cat /proc/PID/status` with a number it shows | that process's `Name`, `Pid`, `State` and numbers |

The same on AArch64 with `make run-aarch64`.

Automated: `cargo test` in `fileserver`, `make handles64-test aarch64-handles-test`, and `make test64`.

---

## 189 · Our crypto library

[The entry](journal/189-crypto.md)

| Do | You should see |
|---|---|
| `cd crypto && cargo test --release` | 12 tests passed: the standards' examples, Wycheproof, OpenSSL's answers |
| `ccrypto` at TheTaaJ's prompt | `crypto: 25 checks, all passed` |
| `python3 -I crypto/tools/vectors.py DIR` (DIR: Wycheproof's `testvectors_v1`) | The vector files again, byte for byte the same |

Automated: `make kernel64-test` (the host tests), `make boot64-test` and `make aarch64-keys-test` (`ccrypto`), all part of `make test64`.

---

## 190 · The file-system benchmark: what file work costs, and where TaajFS spends it

[The entry](journal/190-fsbench.md)

| Do | You should see |
|---|---|
| `with files fsbench all`, with `fsbench` on the disk (`tfstool put DISK bin/fsbench user/target/x86_64-unknown-none/release/fsbench`) | The three measurements and `done in ... ms` |
| A boot with a TaajFS disk | `[fs] ready: TaajFS on the disk, ...; mounted in N ms` |
| `cd fileserver && cargo run --release --example blocks` | The table of blocks per request |
| `make fsbench64-test` | The tables, for 1 and 2 CPUs, a PC and AArch64 |

Automated: `make fsbench64-test` (part of `make test64`).

---

## 191 · libc's overview brought up to date

[The entry](journal/191-libc-overview.md)

| Do | You should see |
|---|---|
| Read the top of `libc/src/lib.rs` | A table for each half of the library: each file, and what it holds |
| `make libc-test` | libc's host tests, all passing: only comments changed |

Automated: nothing new; `make libc-test` is part of `make test64`.

---

## 192 · The port contract written down

[The entry](journal/192-port-contract.md)

| Do | You should see |
|---|---|
| Read `docs/port-contract.md` | What a CPU's `arch/` must provide and may call, what is per CPU outside it, and a checklist for a new CPU |
| `grep -rc target_arch kernel/kernel64/src --include=*.rs`, outside `arch/` | The counts in the contract's section 3 (until an item moves one) |

Automated: none; a document.

---

## 193 · The night of 2026-11-29, continued: the kernel after merge-main

[The entry](journal/193-night-2026-11-29b.md)

| Do | You should see |
|---|---|
| A night in which main moves while a branch with no TheKernel branch is tested | the branch merged, not "has changes not committed: M kernel" |

Automated: the night test itself (`tools/night-test.py`).

---

## 194 · The audited libraries beside ours: Monocypher and BearSSL

[The entry](journal/194-audited-crypto.md)

| Do | You should see |
|---|---|
| `cd crypto && cargo test --release --features c,audited` | 12 tests passed, each for both suites |
| `ccrypto` at TheTaaJ's prompt | `crypto: 50 checks, all passed` |
| `sha256sum` and `sha512sum` of the two tarballs | The sums in `ports/bearssl/UPSTREAM` and `ports/monocypher/UPSTREAM` |

Automated: `make kernel64-test` (the host tests, both suites), `make boot64-test` and `make aarch64-keys-test` (`ccrypto`), all part of `make test64`.

---

## 195 · Differential tests: ours against the audited libraries, on random inputs

[The entry](journal/195-differential.md)

| Do | You should see |
|---|---|
| `cd crypto && cargo test --release --features c,audited --test differential` | 8 passed: a new seed each time |
| `CRYPTO_ROUNDS=20000` before it | The same, with 100 times as many cases (about 10 s) |
| `CRYPTO_SEED=` and a seed a failure named | That failure again |

Automated: `make kernel64-test` (part of `make test64`).

---

## 196 · Constant time and wiping, checked: a branch on the secret bit, found and fixed

[The entry](journal/196-constant-time.md)

| Do | You should see |
|---|---|
| `make crypto-ct-test` | A table of 15 functions on both CPUs, each "as reviewed" (or "inlined"), and `crypto-ct-test passed` |
| `make crypto-timing` | The control **leaks**; every other row "no leak seen" |
| `cd crypto && cargo test --release --features c,audited --test wiping -- --nocapture` | The table: nothing left on the stack, no unwiped Argon2id memory |

Automated: `make crypto-ct-test` and `make kernel64-test` (the wiping test), both part of `make test64`.

---

## 197 · libc-test on TheTaaJ: the C library's first pass rate

[The entry](journal/197-conformance.md)

| Do | You should see |
|---|---|
| `make conformance64-test` | The table: 419 tests, 12.9%, and `conformance64-test passed` |
| `make aarch64-conformance-test` | The same for AArch64: 13.1% |
| `CONFORMANCE_UPDATE=1 make conformance64-test` | The baseline rewritten (`tools/conformance-x86_64.txt`), after a libc change that makes more tests pass |
| `with programs ctrun /ct/list` on a disk with the tests (the test makes it: `build/conformance/x86_64.log.disk`) | One `ct:` line per test, then `ct: done 58` |

Automated: `make conformance64-test` and `make aarch64-conformance-test` (both part of `make test64`).

---

## 198 · fenv.h: the floating-point environment, and libc-test from 13% to 28% and 40%

[The entry](journal/198-fenv.md)

| Do | You should see |
|---|---|
| `make conformance64-test` | 119 of 419, 28.4% |
| `make aarch64-conformance-test` | 167 of 419, 39.9% |
| A C program: `fesetround(FE_UPWARD)`, then `fegetround() == FE_UPWARD`; `feraiseexcept(FE_INEXACT)`, then `fetestexcept(FE_INEXACT)` | Both true (libc-test's `math/fenv` checks these and more) |

Automated: `make conformance64-test` and `make aarch64-conformance-test` (both part of `make test64`).

---

## 199 · Hexadecimal floating point: %a, and 0x1.8p3 read back

[The entry](journal/199-hex-float.md)

| Do | You should see |
|---|---|
| A C program: `printf("%a %.1a %La\n", 0.1, 1.96875, 1.0L)` | `0x1.999999999999ap-4 0x2.0p+0 0x1p+0` |
| `strtod("0x1.8p3", NULL)` | 12 |
| `make conformance64-test` | 123 of 419, 29.4% |

Automated: `make libc-test` (in `make kernel64-test`), `make conformance64-test` and `make aarch64-conformance-test` (all part of `make test64`).

---

## 200 · math.h's exception flags and edge cases: libc-test from 29% to 38% and 49%

[The entry](journal/200-math-flags.md)

| Do | You should see |
|---|---|
| `make conformance64-test` | 162 of 419, 38.7% |
| `make aarch64-conformance-test` | 208 of 419, 49.6% |
| A C program: `feclearexcept(FE_ALL_EXCEPT); sqrt(2.0);` then `fetestexcept(FE_INEXACT)` | Non-zero: the root of 2 is not a double |

Automated: `make libc-test` (in `make kernel64-test`), `make conformance64-test` and `make aarch64-conformance-test` (all part of `make test64`).

---

## 201 · The rest of math.h: libc-test's math from half to 96%

[The entry](journal/201-math-rest.md)

| Do | You should see |
|---|---|
| `make conformance64-test` | 250 of 419, 59.7%; math 192 of 199 |
| `make aarch64-conformance-test` | 245 of 419, 58.5% |
| A C program printing `tgamma(5.0)`, `erf(1.0)` and `sinl(1.0L)` | `24`, `0.842701`, and sin 1 to the x87's 64 bits |

Automated: `make libc-test` (in `make kernel64-test`), `make conformance64-test` and `make aarch64-conformance-test` (all part of `make test64`).

---

## 202 · Keys typed while the display is replaced

[The entry](journal/202-replaced-display-keys.md)

```
make boot64-test
```

| Look for | You should see |
|---|---|
| `build/serial64.log` | `[display] asked to stall`, init replacing the display, `[display] N key events from before the screen was set up taken, 0 lost`, then `unseen` on a line of its own |

By hand, in `make run64`: `display stall 6`, then type `echo hello` and Enter at once. When the display comes back (about 2 s later), `hello` is printed.

Automated: `make boot64-test`, `make aarch64-keys-test`, `make test64`

---

## 203 · The terminal edits the line

[The entry](journal/203-line-discipline.md)

```
make boot64-test
```

| Look for | You should see |
|---|---|
| `build/serial64.log` | `stty: reading 3 keys, raw`, then `raw: 61 \| 09 \| 0a` |
| | every command line on its own line after a prompt, none in the middle of a program's output |

By hand, in `make run64`: type a line with mistakes and Backspace them; Ctrl+U to wipe a line; `stty raw 5` and press keys (arrows show their escape sequences); `cat` and type lines, then Ctrl+D; and while `cprimes 100000000` runs, type `echo hi` and Enter - it shows up after the program ends, at the prompt.

Automated: `make boot64-test`, `make aarch64-keys-test`, `make test64`

---

## 204 · The small missing pieces: search.h, temporary files, strtok and the rest

[The entry](journal/204-missing-small.md)

| Do | You should see |
|---|---|
| `make conformance64-test` | 266 of 419, 63.5% |
| A C program: `char t[] = "/tmp/xXXXXXX"; int fd = mkstemp(t);` | A new file, its name in `t` |
| `strtok` over "a,b,,c" with "," | "a", "b", "c" |

Automated: `make conformance64-test` and `make aarch64-conformance-test` (both part of `make test64`).

---

## 205 · Wide characters and a UTF-8 locale

[The entry](journal/205-wide-utf8.md)

| Do | You should see |
|---|---|
| A C program: `setlocale(LC_ALL, "");` then `mbrtowc` on "é" (2 bytes) | 2 bytes read, the character 0xe9 |
| The same without `setlocale` | 1 byte read, the code unit 0xdfc3 ("C" is one byte a character) |
| `make conformance64-test` | 277 of 419, 66.1% |

Automated: `make conformance64-test` and `make aarch64-conformance-test` (both part of `make test64`); `clib` in `boot64-test`.

---

## 206 · scanf from streams, and numbers read as C reads them

[The entry](journal/206-fscanf.md)

| Do | You should see |
|---|---|
| `echo 12 3.5 > /tmp/n`, then a C program: `fscanf(fopen("/tmp/n", "r"), "%d %lf", &i, &d)` | 2: `i` 12, `d` 3.5 |
| `sscanf("10e", "%lf", &d)` | 0: "10e" is not a number |
| `make conformance64-test` | 279 of 419, 66.6% |

Automated: `make libc-test` (in `make kernel64-test`), `make conformance64-test` and `make aarch64-conformance-test` (all part of `make test64`).

---

## 207 · More than one terminal

[The entry](journal/207-more-terminals.md)

```
make gui64-test
```

| Look for | You should see |
|---|---|
| `build/gui64.log` | `terminal: opened, with a shell of its own`, `[term] another terminal 64x20, in window 3`, `[shell] ready in another terminal (process N)` |
| | `[shell] line: "echo two" (process N)` - not the first shell's number |
| | `[term] window 3: its shell has ended - closing`, then `[display] focus: window 1 "terminal"` |

By hand, in `make run64`: type `terminal` - a second terminal opens; type there, click the first one and type there; `cprimes 100000000` in one while `ls` runs in the other; `exit` or the close box ends it.

Automated: `make gui64-test`, `make aarch64-gui-test`, `make test64`

---

## 208 · A faster malloc: size classes to 8 KiB, a cache per thread, and mistakes caught

[The entry](journal/208-malloc.md)

| Do | You should see |
|---|---|
| `cmem` | `memory: 20 checks, all passed` |
| `cmem twice` | `malloc: free or realloc of a block already freed (the block at 0x…)`, then `cmem was ended by signal 6 (SIGABRT)` |
| `with programs sh -c "TAAJ_MALLOC_CHECK=1 cmem past"` | `malloc: something wrote past the end of a block (…)`, and SIGABRT |
| `cmem past` (no check) | `cmem: wrote past a block, and nobody saw` |
| `cmem bench 4` | `bench: 4 threads, 8000000 rounds, …`: about 230 ms under KVM |

Automated: `heap`'s `cargo test` (in `make kernel64-test`), and `cmem` and `cmem twice` in `boot64-test` and `aarch64-keys-test` (all part of `make test64`).

---

## 209 · Long doubles to the last bit: decimal strtold and %Lf

[The entry](journal/209-long-double.md)

| Do | You should see |
|---|---|
| A C program: `printf("%.25Lg\n", strtold("0.1", 0))` on x86_64 | `0.1000000000000000000013553` (the x87's nearest; a double's would be `0.1000000000000000055511151`) |
| `printf("%Le\n", strtold("1e4000", 0))` | `1.000000e+4000`, not `inf` |
| `printf("%Lg\n", 1e-4940L)` | `1e-4940`: a subnormal, beyond any double |
| `make libc-test` | `strtold: 76052 checks, all the same as the host's` |

Automated: `make libc-test` (in `make kernel64-test`), `make conformance64-test` and `make aarch64-conformance-test` (all part of `make test64`).

---

## 210 · The window manager, a program of its own

[The entry](journal/210-window-manager.md)

```
make gui64-test
```

| Look for | You should see |
|---|---|
| `build/gui64.log` | `[wm] window manager ready`, `[display] a window manager said hello: told it 0 windows` at the start |
| | after `display crash wm`: `[wm] asked to crash`, `[init] wm ended with code -2 - restarting it`, `[display] a window manager said hello: told it 2 windows` |
| | then `[display] window 1 moved to (519, 330)` - the new manager's drag |

By hand, in `make run64`: `counter &`, drag it about; `display crash wm` - the windows stay, and a second later they can be dragged again.

Automated: `make gui64-test`, `make aarch64-gui-test`, `make test64`

---

## 211 · The stack protector and stack probes in C programs

[The entry](journal/211-stack-protector.md)

| Do | You should see |
|---|---|
| `clib smash` | `stack protector: a function's stack frame was overwritten (stack smashing)`, then `clib was ended by signal 6 (SIGABRT)` |
| `with files clib` | `library: N checks, all passed`, the guard check among them |
| `make libc-test` | `stack: the stack protector and the probes, in both CPUs' C` |

Automated: `make libc-test` (in `make kernel64-test`); `clib smash` in `boot64-test` and `aarch64-keys-test`; `bigmem64-test` and `aarch64-bigmem-test` (all part of `make test64`).

---

## 212 · Regular expressions and iconv

[The entry](journal/212-regex-iconv.md)

| Do | You should see |
|---|---|
| `with files clib` | `library: N checks, all passed`, regex among them |
| A C program: `regcomp(&re, "([a-z]+)-([0-9]+)", REG_EXTENDED)`, then `regexec` on `"id: abc-123."` | 0; the match from 4 to 11, the groups 4-7 and 8-11 |
| `iconv_open("UTF-8", "ISO-8859-1")`, then `"caf\xe9"` through it | `café` in UTF-8, 5 bytes |
| `make conformance64-test` | 290 of 419, 69.2% |

Automated: clib in `boot64-test` and `aarch64-keys-test`; `make conformance64-test` and `make aarch64-conformance-test` (all part of `make test64`).

---

## 213 · Minimise, and a task bar

[The entry](journal/213-minimise-task-bar.md)

```
make gui64-test
```

| Look for | You should see |
|---|---|
| `build/gui64.log` | `[display] window 2 minimised`, then `[display] window 2 restored` |
| `build/gui64.log.ppm` | the band with a button for the terminal, navy |

By hand, in `make run64`: `counter &`; click the `_` box in its title bar - it goes, and its button in the band is outlined; click the button - it comes back. Click the terminal's button while the terminal is in front - it is put away.

Automated: `make gui64-test`, `make aarch64-gui-test`, `make test64`

---

## 214 · The tests' disk: 8 MiB

[The entry](journal/214-test-disk-8m.md)

| Do | You should see |
|---|---|
| `make boot64-test`, then the log's `[fs] ready` line | `TaajFS on the disk, … of 2048 blocks free` |
| `disk` in the boot test's session | `disk: 16384 sectors of 512 bytes (8192 KiB)` |

Automated: `boot64-test`, `aarch64-keys-test`, `ahci64-test`, `nvme64-test`, `usb64-test` and `stick64-test` (all part of `make test64`).

---

## 215 · C11 threads, nftw, syslog and ioctl

[The entry](journal/215-more-headers.md)

| Do | You should see |
|---|---|
| `with files clib` | `library: 185 checks, all passed` |
| `log -n 50`, after `with files clib` | `[clib:N] error: syslog says: no such file or directory`, level `error` |
| A C program: `ioctl(1, TIOCGWINSZ, &ws)` | -1, errno ENOTTY |

Automated: clib, and its line in the log, in `boot64-test` and `aarch64-keys-test`; `make conformance64-test` and `make aarch64-conformance-test` (all part of `make test64`).

---

## 216 · complex.h, complex arithmetic, and AArch64's long double functions

[The entry](journal/216-complex.md)

| Do | You should see |
|---|---|
| `with files clib` | `library: 201 checks, all passed`, on either CPU |
| A C program on AArch64 calling `logl(2.0L)` | it links; 0.69314718055994530… to a double's 16 digits |
| `make libc-test` | `complex: 914244 checks, all the same as compiler-rt's` |

Automated: `make libc-test` (in `make kernel64-test`); clib in `boot64-test` and `aarch64-keys-test`; `make conformance64-test` and `make aarch64-conformance-test` (all part of `make test64`).

---

## 217 · wordexp, and J86 done

[The entry](journal/217-wordexp.md)

| Do | You should see |
|---|---|
| `with programs clib` | `library: 212 checks, all passed` |
| `with files clib` | the same, after `clib: wordexp's command substitution not checked: ...` |
| A C program: `wordexp("a $HOME '$x' *.c", &we, 0)` | `a`, your home directory, `$x`, the .c files |
| `wordexp("a | b", &we, 0)` | WRDE_BADCHAR |

Automated: `make libc-test` (in `make kernel64-test`); clib in `boot64-test` and `aarch64-keys-test`; `make conformance64-test` and `make aarch64-conformance-test` (all part of `make test64`).

---

## 218 · Time zones: TZ as POSIX writes it

[The entry](journal/218-time-zones.md)

| Do | You should see |
|---|---|
| `with programs clib` | `library: 218 checks, all passed` |
| A C program with `TZ=IST-5:30`: `strftime(..., "%H:%M %z %Z", localtime(&t))` for t = 0 | `05:30 +0530 IST` |
| `make libc-test` | `time: 1800015 checks of 15 time zones, all the same as the host's` |

Automated: `make libc-test` (in `make kernel64-test`); clib in `boot64-test` and `aarch64-keys-test` (all part of `make test64`).

---

## 219 · Zone files: TZ=Asia/Kolkata, and J103 done

[The entry](journal/219-zone-files.md)

| Do | You should see |
|---|---|
| `with programs clib` | `library: 221 checks, all passed` |
| A C program with `TZ=Asia/Kolkata`: `localtime` of 0 | 05:30, IST |
| `tools/put-zoneinfo.sh DISK` | `put-zoneinfo: 435 zones in /share/zoneinfo` |
| `make libc-test` | `time: 2640843 checks of 15 time zones and 28 zone files, all the same as the host's` |

Automated: `make libc-test` (in `make kernel64-test`); clib in `boot64-test` and `aarch64-keys-test` (all part of `make test64`).

---

## 220 · Windows resized by their corner

[The entry](journal/220-resize.md)

```
make gui64-test
```

| Look for | You should see |
|---|---|
| `build/gui64.log` | `[display] window 2: its program is asked to draw at 300x150`, `[display] window 2 resized to 300x150`, `[counter] resized to 300x150` |
| | `[term] window 3: now 39x15`, then `[term] window 3: told its size, 39x15` |

By hand, in `make run64`: `terminal`, then drag the new window's bottom-right corner; let go - the terminal fits as many cells as there is room for; `stty size` says how many.

Automated: `make gui64-test`, `make aarch64-gui-test`, `make test64`

---

## 221 · The shell's words: braces, ${NAME?word}, and set -u

[The entry](journal/221-shell-words.md)

| Do | You should see |
|---|---|
| `sh -c 'set -u; echo $NOPE'` | `sh: NOPE: parameter not set`, status 2 |
| `sh -c 'echo ${NOPE?no such}; echo never'` | `sh: NOPE: no such`, and nothing else |
| `sh -c 'echo "${NOPE-\'}"'` | `\'` |

Automated: `make libc-test` (in `make kernel64-test`); `boot64-test`, `aarch64-keys-test` and `make64-test` (all part of `make test64`).

---

## 222 · What tcc can compile: time.c's lock, clib's complex numbers

[The entry](journal/222-tcc-compat.md)

| Do | You should see |
|---|---|
| `build/tcc/x86_64/cross/taaj-tcc -I libc/include -c libc/c/time.c` | no output |
| `make libc-test` | `time: ... all the same as the host's` |

Automated: `make libc-test` (in `make kernel64-test`); `boot64-test` and `aarch64-keys-test` (part of `make test64`).

---

## 223 · tcc builds the C library again

[The entry](journal/223-tcc-builds-libc.md)

| Do | You should see |
|---|---|
| `make tcc64-test` | `tcc64-test passed` |
| `make libc-test` | `format: 4147 checks ...` and `strtold: 76052 checks ...`, each twice |
| `build/tcc/x86_64/cross/taaj-tcc -I libc/include -c libc/c/format.c` | no output |

Automated: `make libc-test` (in `make kernel64-test`); `tcc64-test`, `libmake64-test` and their AArch64 twins (part of `make test64`).

---

## 224 · The night of 2026-11-29, continued: the network, and what the TCC tests found

[The entry](journal/224-night-2026-11-29c.md)

| Do | You should see |
|---|---|
| The network down for a minute while the night test fetches or pushes | `night-test: git ls-remote: the network failed (...) - again in 60 s`, and the night going on |
| `python3 -c 'import importlib.util as u; s = u.spec_from_file_location("n", "tools/night-test.py"); s.loader.exec_module(u.module_from_spec(s))'` | nothing: no night starts |

Automated: the night test itself (`tools/night-test.py`).

---

## 225 · libc++'s headers kept: LLVM compiled again only for a real change

[The entry](journal/225-cxx-headers-kept.md)

| Do | You should see |
|---|---|
| `make cxx64`, `touch libc/include/complex.h`, `make cxx64`, then `find build/cxx/x86_64/include -newer libc/include/complex.h` | nothing |

Automated: the night test (`make test64` builds libc++ and LLVM).

---

## 226 · Group commits: the requests waiting together, on the disk together

[The entry](journal/226-group-commits.md)

| Do | You should see |
|---|---|
| `make fsbench64-test` | `fsbench: small files, 1 KiB, 200 of them from 4 threads at once: made and written N us each`, and a column for it in the table |
| `cd fileserver && cargo run --release --example blocks` | `8 programs at once` rows with 0.5 and 0.2 flushes per file |
| `cd taajfs && cargo test held` | the group-commit tests pass |

Automated: `cargo test` in taajfs and fileserver (in `make kernel64-test`); `fsbench64-test`, `boot64-test` and the rest (part of `make test64`).

---

## 227 · A faster pointer, and the screen at its own size

[The entry](journal/227-pointer-and-screen.md)

```
make screen64-test
```

| Look for | You should see |
|---|---|
| `build/screen64.log` | `[display] pointer acceleration 2`, then the last click `left button at (819, 527)` |
| `build/screen64.log.big` | `framebuffer    2560x1600`, `[display] a screen of many pixels: the desktop is 1280x800, each of its pixels 2x2` |

By hand: `make run64`, then `display accel 3` and move the mouse fast; `display accel 0` for one pixel a count. A big screen: `make run64 RUN_SCREEN=2560x1600` (new: QEMU's screen says it is that size) - everything twice as big, and sharp; `RUN_SCREEN=1920x1080` is taken as it is.

Automated: `make screen64-test`, `make test64`

---

## 228 · The editor grows up, and text beyond ASCII

[The entry](journal/228-editor-and-text.md)

```
make edit64-test
```

| Look for | You should see |
|---|---|
| `build/edit64.log` | `[edit] copied 26 bytes`, `[edit] undone: cursor at line 2, column 1`, `[edit] found: cursor at line 3, column 6`, `[edit] cut 10 bytes`, `[edit] saved utf8: 65 bytes, 3 lines` |
| | `[term] characters beyond ASCII: DejaVu Sans Mono, then DejaVu Sans, 19 pixels per em` |

By hand: `make run64`, `edit notes`; type, Shift and the arrows, Ctrl+Z; `cat` a file with accents in the terminal.

Automated: `make edit64-test`, `make aarch64-edit-test`, `make test64`

---

## 229 · The panel, notifications, and keys the system keeps

[The entry](journal/229-panel-and-trusted-path.md)

```
make gui64-test
```

| Look for | You should see |
|---|---|
| `build/gui64.log` | `[display] menu: start counter, asked of the terminal's shell`, `[shell] the panel asked for counter: "counter &"` |
| | `[display] notification: hello from the panel`, `[display] window 5 "counter" asks for attention` |
| | `[display] Ctrl+Alt+Delete: the system's own screen`, `... a passphrase chosen: the screen is locked`, `... unlocked` |

By hand: `make run64`; click "TheTaaJ" in the band; Alt+Tab; `notify hello`; Ctrl+Alt+Delete, L (QEMU's own Ctrl+Alt is taken by its window: use its monitor's `sendkey ctrl-alt-delete`, or a real keyboard on a PC).

Automated: `make gui64-test`, `make aarch64-gui-test`, `make test64`

---

## 230 · TaajFS version 7: the free map on the disk, and hashed directories

[The entry](journal/230-taajfs-7.md)

| Do | You should see |
|---|---|
| `cd fileserver && cargo run --release --example blocks` | `Mounting ... 3` blocks read; a new name in a directory of 2000: about 6 blocks written |
| `make boot64-test`, then `tfstool dump build/serial64.log.disk` | `format version 7`, `free map: index at block N, 0 chunks` |
| `make fsbench64-test` | the mount of a full volume in about 2 ms under KVM |

Automated: `cargo test` in taajfs and fileserver (in `make kernel64-test`), `make tfscheck`; the boot tests and `fsbench64-test` (part of `make test64`).

---

## 231 · A toolkit, pictures, and the first applications

[The entry](journal/231-toolkit-and-applications.md)

```
make edit64-test
```

| Look for | You should see |
|---|---|
| `build/edit64.log` | `[calc] 12+3*4 = 24`, `[view] pic.jpg: 37x29, shown at 37x29`, `[fileman] removed pics/pic.jpg`, `[display] a window asked for a setting: 15 0` |

By hand: `make run64`, click "TheTaaJ" in the band, choose calc, fileman or settings; `view` a picture copied in with `tfstool put`.

Automated: `make edit64-test`, `make aarch64-edit-test`, `make test64`

---

## 232 · Byte order: every device's structures little-endian, and a big-endian CPU to prove it

[The entry](journal/232-byte-order.md)

| Do | You should see |
|---|---|
| `make -j12 bigendian-test` | `bigendian-test passed: every crate's tests as s390x` (or `skipped` without Miri) |
| `cd nvme && MIRIFLAGS="-Zmiri-disable-stacked-borrows -Zmiri-disable-validation" cargo +nightly miri test --target s390x-unknown-linux-gnu` | 14 passed |

Automated: `make bigendian-test` (part of `make test64`).

---

## 233 · Change notification: a channel that is told what changed

[The entry](journal/233-watch.md)

| Do | You should see |
|---|---|
| `make watch64-test` | `change notification (x86_64): watchcheck: 17 checks passed`, and the same for aarch64 |
| `with files watchcheck` in TheTaaJ's shell | `watchcheck: 17 checks passed` |

Automated: `cargo test` in fileserver (in `make kernel64-test`); `watch64-test` (part of `make test64`).

---

## 234 · The everyday tools: grep, find, diff, sort, head, tail; cp -r, rm -r

[The entry](journal/234-tools.md)

| Do | You should see |
|---|---|
| `make tools-check` | `tools-check: 199 cases, all the same as GNU's` |
| `make tools64-test` | `the everyday tools (x86_64): 9 commands as the host's build says, and cp -r, mv, rm -r`, and the same for aarch64 |
| In TheTaaJ's shell: `with readonly grep -n apple docs/readme` | the lines with `apple`, numbered |

Automated: `make tools-check` and `tools64-test` (part of `make test64`); `make libc-test` (getline).

---

## 235 · A virtio GPU for a screen

[The entry](journal/235-virtio-gpu.md)

```
make screen64-test
```

| Look for | You should see |
|---|---|
| `build/screen64.log.gpu` | `[gpu] virtio GPU at 00:..: a 800x600 screen`, `[display] painted the 800x600 screen from ring 3`, `[gpu] the display's first flush shown` |

By hand: `qemu-system-x86_64 -cdrom build/image64.iso -vga none -device virtio-gpu-pci -serial stdio`.

Automated: `make screen64-test`, `make test64`

---

## 236 · GPT: TaajFS in a partition of its own type, as on a PC's own disk

[The entry](journal/236-gpt.md)

| Do | You should see |
|---|---|
| `make tfscheck` | `gpt-check passed` (or a `skip` line without sgdisk) |
| `make gpt64-test` | `GPT (x86_64): fs found the TaajFS partition at sectors 2048 to 18431 ...` and the same for aarch64 |
| `tfstool gpt disk.img volume.img`, then `sgdisk -p disk.img` | one partition from 2048, code `63269D6B-...`, named TaajFS |

Automated: `make tfscheck` (taajfs' tests in `make kernel64-test`); `gpt64-test` (part of `make test64`).

---

## 237 · The shell's words, second part: a case in $( ), and arithmetic expanded first

[The entry](journal/237-shell-words-2.md)

| Do | You should see |
|---|---|
| `make libc-test` | `test result: ok. 38 passed` for sh.rs |
| In TheTaaJ's shell: `sh -c 'A=a; echo $(case $A in a) echo x;; *) echo y;; esac) $((1+$((2))))'` | `x 3` |

Automated: `make libc-test` (in `make kernel64-test`); `conformance64-test` (functional/wordexp) and `make64-test` (part of `make test64`).

---

## 238 · sed, awk, tar and xargs

[The entry](journal/238-text-tools.md)

| Do | You should see |
|---|---|
| `make tools-check` | `tools-check: 644 cases, all the same as GNU's` |
| `make tools64-test` | `the everyday tools (x86_64): 18 commands as the host's build says, tar -x, and cp -r, mv, rm -r`, and the same for aarch64 |
| In TheTaaJ's shell: `with readonly awk '{ n += $2 } END { print n }' docs/readme` | the sum of the second words |
| In TheTaaJ's shell: `with files tar -cf all.tar docs`, then `with readonly tar -tf all.tar` | the archive made, then its names |

Automated: `make tools-check` and `tools64-test` (part of `make test64`).

---

## 239 · Windows moved by keys, a menu bar and a tree, dialogs that ask, icons

[The entry](journal/239-keys-and-toolkit.md)

```
make gui64-test edit64-test
```

| Look for | You should see |
|---|---|
| `build/gui64.log` | `[display] key for the window manager: KeyMove`, `[display] moving or resizing by keys: arrows, Enter, Escape`, `[display] window 1 moved to (551, 330)`, `[display] window 1: its program is asked to draw at 1000x648` |
| `build/edit64.log` | `[edit] asked in a dialog: find`, `[edit] the dialog answered: third`, `[edit] the menu bar opened`, `[edit] menu: Search Go to line`, `[fileman] icons from PNGs: 3 decoded (16x16, 16x16, 16x16)` |
| `build/edit64.log.menu.ppm`, `.dialog.ppm`, `.fileman.ppm` | The Search menu open, the go-to dialog, `fileman` with its icons |

By hand: in a window, Alt+F7, then the arrows, then Enter. `edit note`, then F10. `fileman /`.

Automated: `make gui64-test`, `make edit64-test`, `make test64`.

---

## 240 · High contrast inside the windows

[The entry](journal/240-app-contrast.md)

```
make gui64-test edit64-test
```

| Look for | You should see |
|---|---|
| `build/gui64.log` | `[display] high contrast told to 2 windows`, `[counter] high contrast on`, `[term] window 1: high contrast on`, and `off` for each after it |
| `build/gui64.log.contrast.ppm` | The counter and the terminal black inside, not only their frames |
| `build/edit64.log.calc.ppm` | `calc` in black, white and yellow |

By hand: `display contrast on`, then open `calc` or `edit note`.

Automated: `make gui64-test`, `make edit64-test`, `make test64`.

---

## 241 · The web-site test disks were full

[The entry](journal/241-fix-kill64.md)

```
make kill64-test http64-test aarch64-http-test
```

| Look for | You should see |
|---|---|
| `build/kill64.log.net` | `[fs] ready: TaajFS on the disk, 2085 of 4096 blocks free`, and no `file system is full` |
| `build/http64.log` | The same: 2085 of 4096 free |

Automated: `make kill64-test`, `make http64-test`, `make test64`.

---

## 242 · Pictures taken before, or during, the drawing

[The entry](journal/242-zoom-tear.md)

```
make aarch64-gui-test
```

| Look for | You should see |
|---|---|
| `build/aarch64/gui.log.zoom.ppm`, `.zoom-b.ppm`, `.zoom-c.ppm` | The magnified desktop, three times |
| the test's output | `aarch64-gui-test passed`; a torn picture, if one was taken, as `zoom: torn, and another picture whole: ...` |

Automated: `make gui64-test`, `make aarch64-gui-test`, `make test64`.

---

## 243 · Text in every language

[The entry](journal/243-k117-scripts.md)

```
make languages64-test aarch64-languages-test
```

| Look for | You should see |
|---|---|
| `build/languages64.log` | `[term] loaded NotoSansCJK-Regular.ttf: 13155 glyphs`, and one line for each of the ten other fonts, for `term` and for `edit` |
| the test's output | `terminal: term.1.ppm at (x, y)` for rows 1-7, `editor: edit.2.ppm at ...` for rows 2-7, `languages64-test passed` |
| `build/languages64.log.term.ppm` | the terminal with the seven lines: CJK, Hindi, Tamil, Bengali, Punjabi, Gujarati, Oriya, Telugu, Kannada, Malayalam, Hebrew, Arabic, Thai |

By hand: `make run64`, then `cat` a file in any of those languages, or `edit` it.

Automated: `make languages64-test`, `make aarch64-languages-test`, `make test64`.

---

## 244 · A thread on its last CPU: not needed, and entry 129's unfairness explained

[The entry](journal/244-k101-last-cpu.md)

```
make kernel64-test
```

| Look for | You should see |
|---|---|
| the output of `cargo test --lib` in kernel/kernel64 | `busy_threads_share_the_cpus_though_services_keep_one_queue_never_empty ... ok` |

Automated: `make kernel64-test`, `make test64`.

---

## 245 · make install on TheTaaJ, and J45 closed

[The entry](journal/245-make-install.md)

| Do | You should see |
|---|---|
| `make libmake64-test` | `libmake64-test passed`; its line ends `... and installed them over /lib's and into /bin; all N files byte for byte the host's tcc's` |
| In TheTaaJ's shell: `cd /src/libc/c`, `with programs make install`, then `with programs /bin/sh -c 'echo $((6 * 7))'` | `make` ends with code 0; `42` |

Automated: `libmake64-test` and `aarch64-libmake-test` (part of `make test64`).

---

## 246 · C++: <filesystem>, std::random_device and wide characters

[The entry](journal/246-cxx-files.md)

| Do | You should see |
|---|---|
| `make cxx64-test` | `cxx64-test passed`; in its log, `c++ files: 35 checks, all passed` |
| `make libc-test` | `format: 4154 checks, all the same as the host's printf`, `stdio: 132 checks, all passed`, `wide: 15 checks, all the same as the host's swprintf` |
| In TheTaaJ's shell: `with files cxxfs` | `c++ files: 35 checks, all passed` |

Automated: `cxx64-test` and `aarch64-cxx-test` (part of `make test64`); `make libc-test`.

---

## 247 · Interrupt controllers and timers behind one interface

[The entry](journal/247-interrupt-controllers.md)

| Do | You should see |
|---|---|
| `make boot64-test`, and its log | `[irq] the interrupt controller: local APIC; the timer: TSC and local APIC timer` |
| `make aarch64-test`, and its log | `[irq] the interrupt controller: GICv3; the timer: generic timer` (or `GICv2`) |

Automated: every boot test, as before (`make test64`).

---

## 248 · FAT: USB sticks made elsewhere, and the EFI partition

[The entry](journal/248-fat.md)

| Do | You should see |
|---|---|
| `make fatcheck` | the crate's 16 tests pass, then `fat-check: 40 checks, mtools and fsck.fat agree` |
| `cd fileserver && cargo test fat::` | 4 tests pass |

Automated: `make fatcheck` (part of `make test64`).

---

## 249 · Wake-ups without the directory lock

[The entry](journal/249-k194-wake-lockless.md)

```
make kernel64-test
```

| Look for | You should see |
|---|---|
| the output of `cargo test --lib` in kernel/kernel64 | `wakes_by_waker_and_by_the_clock_need_no_directory ... ok` and `a_waker_outliving_its_thread_wakes_nothing ... ok` |

Automated: `make kernel64-test`, `make test64`.

---

## 250 · Tests that pass under load: typing, fscheck, kills, the disk's interrupts, blk

[The entry](journal/250-sched-under-load.md)

```
make usb64-test
```

| Look for | You should see |
|---|---|
| `build/usb-64.pc`, the shell's lines | `echo aaaaaaaaaaaaaa` (the held key, repeated) and `display accel 0` whole |

Automated: `make test64`.

---

## 251 · More CPUs: 256, sets of any size, and the x2APIC

[The entry](journal/251-sched-cpus.md)

```
make smp64-test
```

| Look for | You should see |
|---|---|
| `build/smp64-20.log` | `[smp] CPU 19 awake`, and no "left asleep" |

Automated: `make kernel64-test` (`smp`, `sched`, `acpi` tests), `make smp64-test`, `make test64`.

---

## 252 · Idle CPUs stop ticking

[The entry](journal/252-sched-wake-idle.md)

```
make boot64-test
```

| Look for | You should see |
|---|---|
| `build/boot64.log` | `[selftest] idle CPUs: at most N timer interrupts each in 50 ticks (K72)`, N well under 25 |

```
make aarch64-gui-test
```

| Look for | You should see |
|---|---|
| `build/aarch64/gui.log` | `[shell] line: "echo Welcome"`: the terminal's first row is the greeting, with nothing typed in front of it (bug 2) |

---

## 253 · Futexes by bucket, a broadcast that moves waiters, semaphores and barriers, and timed waits to the nanosecond

[The entry](journal/253-sched-posix.md)

```
make thread64-test
```

| Look for | You should see |
|---|---|
| `build/thread64.log` | `threads: N checks, all passed`, among them "500 broadcasts to 8 waiters" and the J59 checks |

Automated: `make thread64-test` (x86 and AArch64 `threads.c`), `make test64`.

---

## 254 · Budgets, classes and fair shares, tested before they schedule anything

[The entry](journal/254-sched-contexts.md)

```
cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu policy
```

| Look for | You should see |
|---|---|
| the test output | 6 tests, all ok |

---

## 255 · ASLR: a program's stack and memory at random places

[The entry](journal/255-boot-aslr.md)

```
make boot64-test
```

| Look for | You should see |
|---|---|
| `build/boot64.log` | `[selftest] aslr: one program loaded 8 times: 8 stack tops, 8 memory bases` (7 is possible, rarely) |

Automated: `make kernel64-test` (`regions`), the boot tests (the self-test), `make test64`.

---

## 256 · A boot menu in the UEFI loader

[The entry](journal/256-boot-menu.md)

```
make uefi-menu64-test
```

| Look for | You should see |
|---|---|
| `build/uefi-menu64/boot-2.log` | the menu's three lines, `booting Recovery`, and the kernel's `command line   recovery` |

To try it by hand: put a `menu.cfg` in the ESP's `\kernel\` and `make run64-uefi`.

---

## 257 · The installer, and the kernel on the EFI system partition

[The entry](journal/257-boot-install.md)

`make install64-test` (part of test64) boots two machines in turn:
1. QEMU's PC from the ISO, with the test disk (`/boot` on it) and an empty 64 MiB NVMe disk. `install`, then `install --erase-target`.
2. The host reads that disk: `sgdisk -v` (if installed) finds the table whole; mtools reads the loader and kernel back byte for byte; tfstool reads TaajFS's files.
3. A q35 with OVMF boots from the NVMe disk alone, with no CD. fs finds TaajFS in the second partition, files written by the installer are read, and a file written there is read back by the host.

---

## 258 · Two kernels, A and B, and the rest of the boot menu

[The entry](journal/258-boot-ab.md)

`make ab64-test` (part of test64): a disk made on the host (`tfstool gpt` with a 16 MiB EFI system partition: the loader, kernel A, kernel B, `boot.state` "good=a try=b left=1"), booted alone on a q35 with OVMF, four times:
1. B is tried, comes up and is marked good. `kernels` lists A and B, and `kernels try boot/kernel.elf` puts a new A to be tried.
2. The host makes A junk. The loader takes the try first ("left=0") and cannot load it.
3. The next start gives up on A and boots B by itself.
4. A menu entry `default | recovery`: no network, nothing marked.

After each, the host reads `boot.state` with mtools. `uefi-menu64-test` gained a fourth boot that edits a command line at the menu.

---

## 259 · The BIOS loader built with clang

[The entry](journal/259-boot-secure.md)

```
rm -rf bootloader/build/stage2 && make boot64-test
```

| Look for | You should see |
|---|---|
| the build's output | `clang ... --target=i686-elf ...` for each of stage2's C files |
| `build/boot64.log` | the BIOS boot as before |

---

## 260 · The device manager's table, USB hubs, and two of the fuzzer's finds

[The entry](journal/260-devices-manager.md)

```
make usb64-test
```

| Look for | You should see |
|---|---|
| `build/usb-64.pc` | `[usb] port N: a hub (0409:55aa, full speed), 8 ports` |
| `build/usb-64.q35` | `[usb] port N.1: disk "QEMU QEMU HARDDISK" (46f4:0001, full speed), 24576 sectors (12 MiB) ready` |

Automated: `make kernel64-test` (the `devices` and `usb` crates' tests), `make usb64-test`, `make test64`.

---

## 261 · Devices plugged into a USB hub while the system runs

[The entry](journal/261-devices-usb-hub.md)

`usb64-test` gained a sixth machine, `hothub`: an xHCI controller with a hub on port 1 and nothing else. Once the hub is driven, the monitor adds a keyboard on its third port (`device_add usb-kbd,bus=xhci.0,port=1.3`). It must be enumerated as "port N.3", typed on, removed (`device_del`), seen to go, and the PS/2 keyboard must type again.

---

## 262 · Disks told before the power goes, and NVMe disks of 4 KiB blocks

[The entry](journal/262-devices-storage.md)

```
make nvme64-test power64-test
```

| Look for | You should see |
|---|---|
| `build/nvme64.log.q35` | `blocks of 4096 bytes`, `disk check: all 9 checks passed`, and at the end `[nvme] shut down: the controller has saved its state`, `[init] the disk: shut down` |
| `build/power64.log.pc-off` | `[init] the disk: shut down` before `[init] stopped blk` |

Automated: `cargo test` in `nvme/` (`a_namespace_of_4k_blocks_is_served_in_sectors`: 200 reads and writes at random sectors, the disk compared with a copy; `shutting_down_flushes_tells_the_controller_and_can_be_undone`) and in `ahci/` (`shutting_down_flushes_then_stands_the_disk_by`), `make nvme64-test`, `make power64-test`, `make test64`.

---

## 263 · Programs' output on a busy AArch64 machine, no longer 3200 bytes a second

[The entry](journal/263-devices-interrupts.md)

```
make aarch64-test
```

| Look for | You should see |
|---|---|
| `build/aarch64/*.log` | the same output as before; on a busy machine it comes out sooner |

Automated: the AArch64 boot tests (`make test64`).

---

## 264 · The power button

[The entry](journal/264-devices-acpi.md)

```
make power64-test
```

| Look for | You should see |
|---|---|
| `build/power64.log.pc-button` | `[power] the power button: armed (PM1 events at 0x600, the SCI)`, then `[power] the power button was pressed - telling init`, `[init] the power button was pressed: switching off`, and last `[power] switching off: ...` |

To try it by hand: `make run64`, and in QEMU's monitor (Ctrl-A C on the serial console) `system_powerdown`.

---

## 265 · Sound: an Intel HD Audio driver

[The entry](journal/265-devices-audio.md)

```
make audio64-test
```

| Look for | You should see |
|---|---|
| `build/audio64.log` | `[audio] Intel HD Audio 1.0: codec 0, DAC N to pin N, a ring of 64 KiB`, then `beep: 440 Hz for 500 ms, played` |
| `build/audio64.log.tones` | `tone at ... ms: 500 ms, 440 Hz` and `tone at ... ms: 300 ms, 1000 Hz` |
| `build/audio64.log.wav` | play it on the host: two beeps |

To hear it: run QEMU with `-audiodev pa,id=snd0 -device intel-hda -device hda-output,audiodev=snd0` (or `sdl`) added, and type `beep`.

---

## 266 · Keys typed before the shell's greeting

[The entry](journal/266-term-first-keys.md)

```
cd input && cargo test
make aarch64-gui-test gui64-test
```

| Look for | You should see |
|---|---|
| `cargo test` | `a_new_reader_sees_keys_typed_before_it_asked_after_its_own_text` passes |
| `build/aarch64/gui.log`, `build/gui64.log` | `[shell] line: "echo Welcome"`, never with letters of `counter` in front |

---

## 267 · ab64-test and uefi-menu64-test under load: a boot's time counted from QEMU's start

[The entry](journal/267-ab-test-slots.md)

```
make ab64-test uefi-menu64-test
```

| Look for | You should see |
|---|---|
| `ab64-test passed` | also during a full `make test64`; each `build/ab64.log.*.text` is from this run (its time) |

---

## 268 · Memory: no panic for want of it, objects counted, and a signal before it runs out

[The entry](journal/268-memory-1.md)

Start: `make run64`.

| Type | You should see |
|---|---|
| (the boot) | `[memory] the kernel's reserve: ... frames (... KiB) programs cannot take` and `[selftest] memory pressure: a waiter woken when memory ran low, and the signal gone when it came back` |
| `make bigmem64-test`, its log's `== exhaust ==` part | `bigmem: hold: memory is running low - the signal came`, `bigmem: exhaust: memory low after ... MiB`, `"bigmem" killed: out of memory - the machine has none left`, then the next steps |

Host checks: `cd kernel/kernel64 && cargo test --lib`; `cd heap && cargo test`.

Automated: `make test64`.

---

## 269 · Channels: a call in one step, a wait for room, and no cycles

[The entry](journal/269-ipc-1.md)

Start: `make run64`.

| Type | You should see |
|---|---|
| (the boot, `echoc`) | `[echoc] cycles of two and three channels refused; a chain let through` and `[echoc] a request and its reply in one call` |
| `with programs ipcbench all` | `ipcbench: round trip, two programs, one channel: send and receive median ... ns, ...; channel_call median ... ns, ...` - the two about the same |

Host checks: `cd kernel/kernel64 && cargo test --lib`.

Automated: `make test64`.

---

## 270 · Sealed memory, and programs that share their code with their file

[The entry](journal/270-memory-2.md)

Start: `make run64`.

| Type | You should see |
|---|---|
| (the boot, `echoc`) | `[echoc] sealed memory: refused while writable, then never writable again` |
| `with programs pages` | `pages: held at the start of main: ... KiB started by the shell, ... KiB by posix_spawn` - the second smaller - and `pages: N checks, all passed` |

Automated: `make test64`.

---

## 271 · A buddy allocator, each CPU's own frames, and 2 MiB pages

[The entry](journal/271-memory-3.md)

Start: `make run64`.

| Type | You should see |
|---|---|
| (the boot) | `[selftest] frames: allocate, free, a 2 MiB block and back; the kernel's own are not free` |
| `with programs pages` | `pages: N checks, all passed` |

Host checks: `cd kernel/kernel64 && cargo test --lib`.

Automated: `make bigmem64-test`, `make test64`.

---

## 272 · Memory objects up to 4 GiB, and a program's data copied only when written

[The entry](journal/272-memory-4.md)

Start: `make run64`.

| Type | You should see |
|---|---|
| `with programs pages` | `pages: cow: a written page of the file's data cost 4 KiB; every byte as written` and `pages: 82 checks, all passed` |

Automated: `make bigmem64-test` (`bigobj: all passed`), `make pages64-test`, `make test64`.

---

## 273 · The shared zero page, and a TLB that survives a switch

[The entry](journal/273-memory-5.md)

Start: `make run64`.

| Type | You should see |
|---|---|
| (the boot) | `[selftest] spaces: every TLB tag given back; N switches kept what the TLB held, M forgot it` - with ` (no PCIDs on this CPU: every switch forgets)` on QEMU's own CPU |
| (the boot, `make run64 TAAJ_CPU=max`) | `[memory] PCIDs on: a switch between programs keeps what the TLB remembers of each` |
| `with programs pages` | `pages: 91 checks, all passed` |

Automated: `make pages64-test`, `TAAJ_CPU=max make smp64-test`, `make test64`.

---

## 274 · Speculation mitigations, and separate tables for programs

[The entry](journal/274-memory-6.md)

Start: `make run64`.

| Type | You should see |
|---|---|
| (the boot) | `[cpu] speculation: ...`, and on QEMU's own PC CPU `[memory] separate tables for programs (K94): this CPU leaks kernel memory (Meltdown)` |
| (the boot, `make run64 TAAJ_CPU=max`) | `[memory] separate tables for programs: not needed (the CPU does not leak kernel memory)`, and `[selftest] speculation: branch guesses dropped N times between programs (K110)` |

Automated: `make test64`; `make KERNEL64_FEATURES=separate-tables TAAJ_CPU=max boot64-test`.

---

## 275 · Ports, and services with several threads

[The entry](journal/275-ipc-2.md)

Start: `make run64`.

| Type | You should see |
|---|---|
| (the boot, `echoc`) | `[echoc] a port: 300 channels in one wait; a key handed out once, again when bound again` |
| `with programs ipcbench all` | `ipcbench: 4 clients, 50 us of work a request: a server with 1 thread N requests/s, with 4 threads M requests/s; every reply its own request's, no client served by two threads at once: yes` |

Automated: `make ipcbench64-test`, `make test64`.

---

## 276 · Messages of 16 KiB

[The entry](journal/276-ipc-3.md)

Start: `make run64`.

| Type | You should see |
|---|---|
| `with programs fsbench` | its rates, against the entry before's |

Automated: `make fsbench64-test`, `make test64`.

---

## 277 · The rest of wordexp, and AArch64's long double to its last bits

[The entry](journal/277-libc-1.md)

| Do | You should see |
|---|---|
| `make libc-test` | `ld128: 17 functions within their bounds of libquadmath's (2 ulps, more for 4), and their special values` |
| `make aarch64-keys-test` | `library: N checks, all passed` |
| In TheTaaJ's shell: `sh -c 'printf "%s-%03d\n" a 7'` | `a-007` |

Automated: `make libc-test`; `make conformance64-test`, `make aarch64-conformance-test`, `make test64`.

---

## 278 · Loopback, UDP and non-blocking sockets from C, poll on sockets, more sockets

[The entry](journal/278-net-1.md)

Start: `make run64`.

| Type | You should see |
|---|---|
| `cnet self` | `cnet: self: 28 checks, all passed` |

Automated: `make tcp64-test`, `make test64`.

---

## 279 · DHCP, DNS, and the network measured

[The entry](journal/279-net-2.md)

Start: `make run64`.

| Type | You should see |
|---|---|
| (nothing; in the log) | `[net] the address is DHCP's, from 10.0.2.2, for 86400 s; the name server is 10.0.2.3` |
| `netinfo` | a `dns      10.0.2.3` line |
| `cnet resolve localhost` | `cnet: localhost is 127.0.0.1, port 80` |

Automated: `make tcp64-test` (DHCP and getaddrinfo), `make netbench64-test` (the numbers), `make test64`.

---

## 280 · Random first numbers, IP fragments and ICMP errors, and who may listen where

[The entry](journal/280-net-3.md)

Start: `make run64`.

| Type | You should see |
|---|---|
| `udpsend 10.0.2.2 9 hello` | `udpsend: 10.0.2.2:9: nothing is listening on that port there` |
| `cnet serve 80 1` | `cnet: port 80: this program was not given that (the files, or a port below 1024)` |
| `netfilter drop 10.0.2.2 icmp` | `netfilter: 1 rules` |
| `ping 10.0.2.2 1` | `no answer from 10.0.2.2: seq=1` |
| `netfilter clear`, then `ping 10.0.2.2 1` | the ping answered |
| `netinfo` | `pieces` and `filtered` lines |

Automated: `make ip64-test`, `make tcp64-test`, `make test64`.

---

## 281 · The card's own work, and the time from the network

[The entry](journal/281-net-4.md)

Start: `make run64 RUN_NIC=e1000e` (an Intel card: QEMU's virtio card offers no offloads over its own network).

| Type | You should see |
|---|---|
| (nothing; in the log, with an Intel card) | `[net] the card finishes checksums, checks them, cuts segments` |
| `timesync 10.0.2.2:PORT` (a time server on the host) | `timesync: the clock is now ...` and the kernel's `[clock] set to ...` line |

Automated: `make e1000-64-test`, `make tcp64-test`, `make netbench64-test`, `make test64`.

---

## 282 · TaajFS version 8: checked blocks, big files, owners and symbolic links

[The entry](journal/282-taajfs-8.md)

Start: `make run64`. There's no `ln` program yet, so links are made by programs (libc's `symlink`), as times.c does.

| Type | You should see |
|---|---|
| `ls -l /` | the names, sizes and times as before (the disk was raised to version 8 at mount) |

On the host, after a run: `tools/tfstool-rs/target/release/tfstool fsck build/taaj-disk.img` should say the volume is clean (exit 0); `tfstool dump` shows `format version 8` and each file's mode and owner.

Automated: `make times64-test` (links, modes, owners and times, 73 checks), `make fsbench64-test`, `make test64`.

---

## 283 · What 2026-12-01's night tests taught: half the time was waste

[The entry](journal/283-test-lessons.md)

Nothing to boot. `python3 tools/ready-check.py` in a branch says what would stop its night test (about a second); `flock /tmp/taaj-test64.lock python3 tools/ready-check.py --full` adds `unsafe-check`. On a night test, the report shows "**not ready** (ready-check)" for a branch it stops, "**passed, but the tree changed**" for one whose build changed a tracked file, and the runner's output says how many files kept their time.

---

## 284 · The desktop lane's last items: not built, and why

[The entry](journal/284-desktop-rest.md)

Nothing to test: nothing was built. This entry only records what K45, K125's rest and K127's rest wait for.

(The entry had no testing note at first. The night test of 2026-12-01 passed it, and then merge-item stopped: `tools/testing-notes.py` takes every entry's "Testing note", and found none here.)

---

## 285 · K?-blk-stall measured: gone since K91, and a fix that made no difference

[The entry](journal/285-blk-stall.md)

Nothing to boot. Running the night runner: after changing `tools/night-test.py`, stop the runner and start it again - a running runner keeps the code it started with. Its report's "ready-checks" time now counts only the checks, not the wait for the test64 lock.

---

## 286 · K?-watchdog-under-load: a memory object was zeroed with interrupts off

[The entry](journal/286-watchdog-under-load.md)

A new kernel log line, `[clock] CPU 0 had no tick for N ms`: CPU 0 went more than 250 ms without a timer interrupt. In a log beside `has not answered`, it says the machine (or CPU 0) stood still, and the lines before it say what was running. To stop a test by hand: kill its process group, not just its script, and check `lsof /tmp/taaj-test64.lock` is empty afterwards: a left-over test script holds the lock, and the next test waits for it without a word.

---

## 287 · K10: several disk requests at once; K?-watchdog-under-load closed

[The entry](journal/287-disk-queue.md)

`[blk] virtio disk ... queue of N, 8 at once` and `[nvme] ... KiB a command, 8 at once` say how many requests the driver takes at once. `blkcheck`'s line `in flight at once: 8 reads, N answered before one sent earlier; the driver takes 8 at a time; A us together, B us one at a time` gives the measurement: B against A is what several at once gains on that machine. The disk test's counts are now 390 checks (writable) and 365 (read-only).

---

## 288 · K9: NCQ - a SATA disk with 8 commands in flight

[The entry](journal/288-ahci-ncq.md)

`[ahci] AHCI 1.0 controller ... (12 MiB), 8 at once (NCQ), MSI interrupts`: NCQ is on, 8 deep. A controller or disk without it says "one at a time". `disk check` has 10 checks now (was 9) in `ahci-test`, `nvme-test` and `usb-test`. Its new line `disk check: 8 reads in flight: A us together, B us one at a time` is what several requests at once gain through that driver: B against A. Through `usb`, which serves one at a time, the two are about the same.

---

## 289 · K?-night-keep-logs: a failed try's logs kept before the retry

[The entry](journal/289-night-keep-logs.md)

When a night test retries a part, `~/.cache/taaj-night/logs/STAMP/BRANCH-N-first/` holds what the first try wrote. Look there first for a part that "failed once: flaky?".

---

## 290 · K76, K12: several disks, and the installer chooses among them

[The entry](journal/290-devices-disks.md)

`make install64-test`: `build/install64.log.live` has `[init] the third disk (nvme, ...): for the installer, as "install.disk.2"` and the `== list ==`, `== choose ==` steps. A machine with more than one disk besides the system's now starts a driver for each of them, up to three.

---

## 291 · K195 measured and closed; K191's several timers

[The entry](journal/291-sched-2.md)

`clib: N raises in 50 ms beside a 1 ms timer, M handled late` must say 0 late: a signal `raise`d is handled on the raising thread, never on libc's timer thread (SIGNALS_REFUSE).

`clib: in 60 ms, a timer every 4 ms rang N times, one every 5 ms called M times` and `clib: a 2 ms timer held 12 ms: overrun N at its next ring` in the boot logs. `SCHEDBENCH_CPUS="8 12" make schedbench64-test` runs the scheduling benchmark on other machines than 1, 2 and 4 CPUs.

---

## 292 · K48's microphone and K47's audio service: recording, and several programs at once

[The entry](journal/292-audio-2.md)

`audio64-test` now has two codecs, the second (`hda-micro`) on QEMU's "none" audio. The driver's description line ends `; in: codec 1, pin 5 to ADC 4`. `[mixer] stream N: R Hz, C channel(s)` is each program's sound, with `, with others playing` when it is mixed with another. The driver now always plays at 44.1 kHz stereo, whatever the programs' rates: those are the mixer's. `build/audio64.log.tones` has `mixed-tones.py`'s line for the two beeps at once, and `build/audio64.log.mic.wav` is the recording read off the disk.

---

## 293 · K191's last part: `poll` and `select` wait to the nanosecond

[The entry](journal/293-poll-ns.md)

`clib: poll(2 ms) took N us at least, of ten` in the boot logs: a 2 ms `poll` waited to the nanosecond (K191), not to the tick.

---

## 294 · K133 on AArch64: the boot menu, its command line through the device tree

[The entry](journal/294-boot-menu-a64.md)

`make aarch64-menu-test`: `build/aarch64/menu/boot-{1,2,3}.log`. On AArch64 a command line from the menu is in the device tree's `/chosen` `bootargs`; the kernel prints `  command line   ...` after `[tree] machine`.

---

## 295 · The night of 2026-12-01: fifteen grouped branches, and what only the night's checks saw

[The entry](journal/295-night-2026-12-01.md)

| Do | You should see |
|---|---|
| `make unsafe-check` and `make coverage` on a branch before it goes in the queue | `every unsafe block ... says why` and `every crate at or above its floor` |

Automated: the night test itself (`tools/night-test.py`); its report is in `~/.cache/taaj-night/reports/20261201-190556.md` on TheJat-WSL.

---

## 296 · Services described in files, `service`, and shutdown in order

[The entry](journal/296-services-1.md)

Start: `make run64`

| Type | You should see |
|---|---|
| `service list` | a line per service: `fs running, watched`, `tmp running (the fs program)`... |
| `service stop dev` then `service status dev` | `dev stopped` twice, and `[init] stopped dev, when asked` in the log |
| `service start dev` | `dev started` |
| `service stop registry` | `service: registry cannot be stopped: the system runs on it` |
| `poweroff` | the services stopped in the reverse of the `[init] started:` line |

Automated: `make boot64-test`, `make power64-test`, `cargo test` in `servicefile/`, `make test64`.

---

## 297 · Every service watched, and a request that kills one refused

[The entry](journal/297-services-2.md)

Start: `make run64`

| Type | You should see |
|---|---|
| `poisoned` | died twice, refused the third time, `the file service is there` |
| `service list` | `registry running, watched`, `tmp running (the fs program), watched`, `dev running, watched`, `proc running, watched` |

Automated: `make boot64-test`, `make aarch64-test`, `cargo test` in `servicefile/`, `make test64`.

---

## 298 · Switching off asked apart, and a manifest per program

[The entry](journal/298-services-3.md)

Start: `make run64`

| Type | You should see |
|---|---|
| `with programs askoff` | `askoff: init said: error: switching off is not asked on this channel` |
| `poweroff` | the machine switches off, as before |
| `ls`, `cat`, `ping 10.0.2.2`, `httpd` | each works as before: each now gets what its manifest says |

Automated: `make boot64-test`, `make power64-test`, `cargo test` in `servicefile/`, `make test64`.

---

## 299 · init started again: keeper, the first process

[The entry](journal/299-services-4.md)

Start: `make run64`

| Type | You should see |
|---|---|
| `service restart init` | `init is starting again`, then `[keeper] init ended (code 0) - starting it again` and `[init] adopted, still running: ...` in the log |
| `service list`, `ls` | answered as before: the same services, the same files |

Automated: `make boot64-test`, `make power64-test`, `make test64`.

---

## 300 · Open files and watches outlive the file service

[The entry](journal/300-services-5.md)

Start: `make run64`

| Type | You should see |
|---|---|
| `with files survive` | `the open file was read through the same handle: kept` and `the watch heard of survive/new` |

Automated: `make boot64-test`, `cargo test` in `fileserver/`, `make test64`.

---

## 301 · The machine's settings, and an audit log

[The entry](journal/301-services-6.md)

Start: `make run64`

| Type | You should see |
|---|---|
| `setting set time.zone utc`, then `setting get time.zone` | `setting: time.zone=utc`, then `utc` |
| `setting list` | every setting, `name=value` |
| `service stop dev`, `service start dev`, then `audit` | numbered records: the names programs were given, and `init: stopped dev, when asked` |

Automated: `make boot64-test`, `cargo test` in `servicefile/`, `make test64`.

---

## 302 · The kernel's log behind a right, and one copy per message

[The entry](journal/302-ipc-4.md)

Start: `make run64`

| Type | You should see |
|---|---|
| `with programs logcheck` | `may write the kernel log: yes`, then the child's `no; its write refused: yes` |
| `with programs ipcbench all` | round trips as above |

Automated: `make boot64-test`, `make ipcbench64-test`, `make test64`.

---

## 303 · An interface description language, versions, an ABI check, and pages

[The entry](journal/303-ipc-5.md)

Start: `make run64`

| Type | You should see |
|---|---|
| `audit`, `setting get time.zone` | as before: the services speak the written-out protocols, byte for byte the same |

On the host: `make idl` (writes `protocols/`, `docs/protocols/`), `make idl-check`. Change a field's type in `idl/audit.idl` and run `make idl-check`: it says the layout changed and a new version is needed.

Automated: `make idl-check`, `cargo test` in `tools/idl/` and `protocols/`, `make test64`.

---

## 304 · Every protocol described

[The entry](journal/304-ipc-6.md)

On the host: `make idl-check`; `cargo test` in `protocols/`; the pages in `docs/protocols/`.

Automated: `make idl-check` (in `make test64`).

---

## 305 · Each CPU's own small blocks in the kernel heap, and private mappings copied on write

[The entry](journal/305-memory-7.md)

Start: `make run64`

| Type | You should see |
|---|---|
| `with programs pages` | `pages: private file mapping: the second cost 0 KiB, a written page 4 KiB`, then `pages: N checks, all passed` |

Automated: `cargo test` in `heap/`, `make pages64-test`, `make aarch64-pages-test`, `make smp64-test`, `make test64`.

---

## 306 · Page tables of any shape, the page size asked, PCI Express on AArch64, and DMA that does not see the caches

[The entry](journal/306-arch-2.md)

Start: `make run64`

| Type | You should see |
|---|---|
| `top` | memory in MiB, from the page size the kernel answers |

On AArch64, with a disk on NVMe: `make aarch64-pci-test` boots three machines whose disks are on AHCI, NVMe and a USB stick, each on the PCI bus the kernel found in the device tree.

Automated: `cargo test` in `kernel/kernel64/`, `virtio/`, `ahci/`; `make aarch64-pci-test`, `make aarch64-e1000-test`, `make aarch64-test`, `make test64`.

---

## 307 · A generic pager, pages given back when memory is short, and swap

[The entry](journal/307-memory-8.md)

Start: `make run64`, then (with less memory to see swap work) as the test does.

| Type | You should see |
|---|---|
| `pagecheck` | `512 pages read: 512 asked of the pager`, then after memory ran short `512 pages given back meanwhile and asked of the pager again; every byte as the pager gave it` |
| `swapcheck 64` | `64 MiB of swap memory: 16384 pages written and read back ...; every page as written` |

Automated: `make swap64-test`, `make aarch64-swap-test`, `make test64`.

---

## 308 · K65: a server lent its client's priority for a call

[The entry](journal/308-lent-priority.md)

`[selftest] timer` and its panic `the clock counted N ticks in M ms`: since this entry, the ticks are checked against the time the ten interrupts took, not against the ten. A host that stalls QEMU bunches the interrupts; that fails only if their rate is off by more than 2 or 3 times.


`threadcheck: a server at nice 19, 4 threads busy at nice 5: ...` in `build/thread64.log` and `build/aarch64/thread.log`. A plain request not answered is the expected inversion; the call's times are the loan working. SCHED_GET reads a thread's own priority, never a loan; the scheduler's `running_priority` is what it runs at.

---

## 309 · The night test's lessons of 2026-12-03: a part's mark after the prompt, and the menu test's slot

[The entry](journal/309-test-lessons.md)

`FAIL: <machine>: <why>` from a part not found, with the line in the log: since this entry, a part's mark is found after the prompt too (`taaj:/> == info ==`).

---

## 310 · The link noticed, a web server for more than one at a time, and a routing table

[The entry](journal/310-net-5.md)

Start: `make run64` (one card), or as `route-test.sh` does with two.

| Type | You should see |
|---|---|
| `httpd 8080` | serving; a browser on the host (port 8080 forwarded) loads a page and its files on one connection |
| `ping 192.168.7.2` (two cards) | answers, through the second card |

Automated: `cargo test` in `net/`, `make route64-test`, `make aarch64-route-test`, `make http64-test`, `make net64-test`.

---

## 311 · TCP's window scale, timestamps, selective acknowledgments and keepalive

[The entry](journal/311-net-6.md)

Start: `make run64`

| Type | You should see |
|---|---|
| `netfilter loss 10` (with net.admin), then `httpd 80` and a browser on a forwarded port | pages still load, a little slower; `netinfo` counts segments sent again |

Automated: `cargo test` in `net/`, `make lossy64-test`, `make netbench64-test`.

---

## 312 · Frames through shared rings

[The entry](journal/312-net-6b.md)

Start: `make run64`

| Type | You should see |
|---|---|
| `niccheck` (with a peer: `make net64-test`) | `[niccheck] N checks, all passed`, the rings' among them |
| `netbench` against `netbench-host.py` | TCP out and in about twice what net-6 showed |

Automated: `cargo test --release` in `ring/`, `make net64-test`, `make netbench64-test`.

---

## 313 · Swap, encrypted

[The entry](journal/313-crypto-2.md)

Start: `make run64`

| Type | You should see |
|---|---|
| (at boot, in the log) | `[swapd] ready: memory swapped to /var/swap, up to 1024 MiB, each page encrypted with a key made at boot` |
| `swapcheck` | `swapcheck: ... every page as written` |

Automated: `make swap64-test`, `make aarch64-swap-test` (both read `/var/swap` from the disk afterwards).

---

## 314 · A call on the caller's CPU both ways (K192, K199), the night's stalls explained, and the firmware that hangs

[The entry](journal/314-sched-5.md)

`threads: N checks` in `thread64-test` and `aarch64-thread-test`: 59 since this entry (cancels inside waits, cleanup handlers, robust mutexes). `ipcbench`'s `channel_call` line on 2 CPUs: about what it is on 1 since this entry (K192, K199); the plain send-and-receive round trips are not calls, and cross CPUs as before.

`the firmware stopped before starting the loader: booted again` in `aarch64-uefi-test`'s output: AAVMF hung after its banner under multi-threaded TCG (this entry); the boot was made again.

---

## 315 · Scheduling contexts, classes and shares between processes (K97-K100)

[The entry](journal/315-sched-contexts-2.md)

`threadcheck: on one CPU, nice 0 and nice 5 ...` and the context, client and share lines in `thread64-test` and `aarch64-thread-test`: the classes, budgets and shares (K97-K100) seen working.

---

## 316 · A kernel that runs where it is put, programs at random places, and installed disks that boot by BIOS (K135, K25, K132/K134)

[The entry](journal/316-boot-3.md)

- `uefi-place64-test` (new):
  - "a relocatable kernel (K135): at its linked place ... with place=random at ..." - the kernel booted where the UEFI loader put it.
- `[selftest] aslr: ... N places for its code` (`boot64-test`, `aarch64-test`): programs' code at random places.
- `ab64-test`'s last line:
  - "by BIOS too: A tried and marked good, B broken and given up on after one try, A booted by itself" - the A/B rules by the BIOS loader.
- `install64-test`'s last line:
  - "... and by BIOS too" - an installed disk boots without UEFI.

---

## 317 · The serial port's own interrupt, a queue per CPU, and an IOMMU (K22, K79, K27, K80)

[The entry](journal/317-devices-irq-dma.md)

- `iommu64-test` (new): a q35 with QEMU's VT-d, the disk on NVMe and QEMU's edu device. Its last line:
  - "the IOMMU confined each device: NVMe's disk worked through it, edu reached its own memory and a page mapped for it, and its write after the mapping closed was refused".
- `nvme64-test`: "8 at once in 4 queue(s)", and "[pci] ...: MSI-X entry N, a line of its own, message to 0xfee0N000" - the queues' interrupts round the CPUs (K79).
- `[selftest] serial: N bytes by M transmit interrupts` (every PC boot): programs' output written by COM1's interrupt (K22).
- A typed line that did not run now leaves `$LOG.cpus`: each CPU's RIP, RSP and CS, twice a second apart (`qemu-boot.sh`).

---

## 318 · USB as a bus, and USB 3 hubs (K78, K2)

[The entry](journal/318-devices-usb-2.md)

- `usb64-test`: the tests wait for `usbhid`'s "[usbhid] port N: keys from 0627:0001", not `usb`'s "keyboard ... ready" (bug 2). The sticks are `usbstorage`'s: "[usb] port N: a stick (...) - to usbstorage", then "[usbstorage] port N: disk "QEMU QEMU HARDDISK" ... ready" (a second: "... ready - another stick, not the disk"). The stick machine's `disk stall` restarts `usbstorage`, not `usb`; the keyboard typing the steps is a USB one on the same controller.
- `stick64-test`: the stick is named by `usbstorage`.
- At poweroff with a stick as the disk: "usbhid kbd shell fs usbstorage usb" in that order.

---

## 319 · IPv6

[The entry](journal/319-net-7.md)

Start: `make run64` (QEMU's network advertises `fec0::/64`)

| Type | You should see |
|---|---|
| (at boot, in the log) | `[net] IPv6: fe80::5054:ff:fe12:3456 on the wire`, `the router is fe80::2`, `this machine is fec0::5054:ff:fe12:3456/64` |
| `ping fec0::2` | `56 bytes from fec0::2: seq=1 ttl=255 ...` |
| `netinfo` | `ipv6     fec0::5054:ff:fe12:3456/64`, `router6  fe80::2` |

Automated: `cargo test` in `net/`, `make ipv6-64-test`, `make e1000-64-ipv6-test`, `make aarch64-ipv6-test`.

---

## 320 · /mnt: a FAT volume on a second disk

[The entry](journal/320-files-1.md)

Start: `make run64` with a second disk that is FAT (e.g. `mkfs.fat -C stick.img 65536` and `-drive file=stick.img,format=raw,if=none,id=m0 -device virtio-blk-pci,drive=m0`)

| Type | You should see |
|---|---|
| (at boot, in the log) | `[mnt] ready: install.disk's Fat32 at sectors 0 to ..., at /mnt` |
| `ls /mnt` | the volume's files |
| `write /mnt/note.txt hello`, then `cat /mnt/note.txt` | `hello` |

Automated: `make mnt64-test`.

---

## 321 · Hard links: TaajFS version 9

[The entry](journal/321-taajfs-9.md)

Start: `make run64`

| Type | You should see |
|---|---|
| `write a one` then `ln a b`, then `append b two` and `cat a` | `one` and `two` |
| `rm a`, then `cat b` | still both lines |
| `ln docs d2` | `ln: docs as d2: is a directory` |

Automated: `cargo test` in `taajfs/` and `fileserver/`; `make boot64-test`.

---

## 322 · Several disk requests in flight, and a page cache shared with programs

[The entry](journal/322-taajfs-10.md)

Start: `make run64`

| Type | You should see |
|---|---|
| (nothing new to type: every `mmap` of a file by a C program uses it) | |

Automated: `cargo test` in `taajfs/` and `fileserver/`; `make pages64-test`, `make fsbench64-test`.

---

## 323 · Sockets that outlive the network service, and TLS 1.3

[The entry](journal/323-net-8.md)

Start: `make run64` with a server on the host: `openssl s_server -www -tls1_3 -accept 4433 -cert tls/tests/certs/leaf.pem -key tls/tests/certs/leaf.key.pem -cert_chain tls/tests/certs/intermediate.pem`, and root.der on the disk (`tfstool put DISK root.der tls/tests/certs/root.der`)

| Type | You should see |
|---|---|
| `tlsget 10.0.2.2 4433 taaj.test root.der` | `tlsget: TLS 1.3 with taaj.test, ...; its certificate checked`, then `HTTP/1.0 200 ok` and OpenSSL's page |
| `tlsget 10.0.2.2 4433 other.test root.der` | `tlsget: refused: a certificate that is not good, or not for this name` |
| `netsurvive` | `[netsurvive] 13 checks, all passed` |

Automated: `cargo test --features audited` in `tls/`; `make tcp64-test`.

---

## 324 · Packages: a signed format, and the test disks made of them

[The entry](journal/324-crypto-1.md)

Start: on the host, after a build (`make user64`)

| Type | You should see |
|---|---|
| `tools/pkgtool/target/release/pkgtool installed build/serial64.log.disk` | each program, `0.1.0` |
| `tools/tfstool-rs/target/release/tfstool get build/serial64.log.disk var/packages/ls` | `package ls`, its key id, `file bin/ls`, its manifest |
| `tools/pkgtool/target/release/pkgtool key /tmp/mine` then `pkgtool show A.pkg --trust /tmp/mine.pub` | `signed by a key not trusted` |

Automated: `cargo test --features audited` in `pkg/`, `cargo test` in `tools/pkgtool`; `make boot64-test`.

---

## 325 · Tier 1 on both CPUs: the table, and six tests more on AArch64

[The entry](journal/325-arch-3.md)

Automated: `make aarch64-top-test aarch64-trace-test aarch64-profile-test`.

---

## 326 · What the night of 2026-12-04 taught: a full disk, a sleeping machine, and six parts that failed once

[The entry](journal/326-test-lessons-2.md)

Start: `make run64`

| Type | You should see |
|---|---|
| `with files basics speed` | `basics: 4 MiB in 64 writes took N ms: N KiB/s` |
| `ls /mnt` (with a FAT disk as the second disk) | its files, on the first try after boot |

Automated: `cargo test` in `syslog/`; `make crash64-test mnt64-test basics64-test aarch64-basics-test`.

---

## 327 · The keyring: keys a program may use but never read

[The entry](journal/327-crypto-2b.md)

Start: `make run64`

| Type | You should see |
|---|---|
| `keyring state` | `keyring: locked` |
| `keyring unlock < pass` (the file put on the run disk from the host first: `tfstool put build/run64.disk pass FILE`; `write pass ...` would put the passphrase in the log with its line) | `keyring: unlocked (a new ring, made with this passphrase)` the first time; `keyring: unlocked` after |
| `keyring unlock` | `keyring: typed here, the passphrase would be shown ...` |
| `keyring make sign mine` then `keyring public mine` | `keyring: made mine, a sign key`, then 64 hex digits |
| `keyring list` / `keyring lock` / `keyring forget mine` | `mine` / `keyring: locked` / `keyring: forgot mine` |
| `keycheck` | `[keycheck] 44 checks, all passed` (on a disk whose ring was made with keycheck's passphrase, or none) |

Automated: `cargo test --features audited` in `keyring/`; `make keyring64-test aarch64-keyring-test`.

---

## 328 · Files while the disk's driver is stopped as hung

[The entry](journal/328-services-7.md)

Start: `make run64`

| Type | You should see |
|---|---|
| `with files killcheck times t 50 &`, then at once `disk stall 3` | `disk: the driver will answer nothing for 3 s`, `[init] blk has not answered for 2 s - stopping it`, then `killcheck: wrote 50 of 50 files of 8192 bytes, each with its time, N tries again` |
| `with files killcheck check-times t 50` | `killcheck: 50 files of t, all as written, each with its time` |

Automated: `make stall64-test aarch64-stall-test`.

---

## 329 · Flaky parts found before the night does, and a night that slept

[The entry](journal/329-ci-2.md)

Start: in a checkout, after `make test64`'s builds.

| Type | You should see |
|---|---|
| `make repeat PARTS="crash64-test" TIMES=2` | `repeat: round 1/2: all 1 passed (N s)`, the same for round 2, then the table: `crash64-test`, 2 runs, 0 failed |
| `make repeat` | `usage: make repeat PARTS="PART ..." TIMES=N ...` |

Automated: none of its own. It is the tool the parts are checked with.

---

## 330 · Our own ISO writer

[The entry](journal/330-iso-1.md)

Start: on the host, after `make mkiso`

| Type | You should see |
|---|---|
| `tools/mkiso/target/release/mkiso -b stage1.bin -o /tmp/t.iso build/iso64` | nothing, and `/tmp/t.iso` |
| `xorriso -indev /tmp/t.iso -find /` | `'/STAGE1.BIN'`, `'/KERNEL/KERNEL.ELF'`, ... |
| `make run64` | TheTaaJ booting from `image64.iso`, made by mkiso |

Automated: `cargo test` in `tools/mkiso`; `make boot64-test stick64-test install64-test`.

---

## 331 · A yield gives the CPU away again, three faults on main, and a race in the log test (sched-yield)

[The entry](journal/331-sched-yield.md)

- `selftest::threads` checks a yield on real CPUs only roughly: after the start barrier, three in a row of one thread fails. The rule itself - a yielding fair thread gives way whatever its deadline - is checked exactly by the host test.

Part 2 (main-fixes):

- `manydev64-test` (new): a q35 with 40 root ports - more PCI functions than a channel holds; every one must reach init, at boot and when keeper starts init again.
- A machine to try by hand: VMware Workstation, the ISO as a SATA CD under UEFI, a TaajFS disk (`make run-disk RUN_DISK=build/vmware-disk.img`, then `qemu-img convert -f raw -O vmdk`) on SATA. Its log should say `[pci] N of N functions handed to init` and `[fs] ready: TaajFS on the disk`, and `ls` list the files.

---

## 332 · What the night's test64 runs found (2026-12-03)

[The entry](journal/332-test-day-fixes.md)

- `threadcheck`'s K98 measure must be at least 270 ms (it was 150).

---

## 333 · zlib on TheTaaJ's disk, for programs compiled there

[The entry](journal/333-ports-zlib.md)

Start: `make run64` (the run disk has zlib on it beside tcc)

| Type | You should see |
|---|---|
| `ls /include` | `zlib.h` and `zconf.h` among the C library's headers |
| `ls /lib` | `libz.a` beside `libc.a` |

Automated: `make tcc64-test aarch64-tcc-test` (`zhello: zlib 1.3.2, 2000 bytes in ... and back, crc32 ...; hello.gz written and read back`).

---

## 334 · NASM on TheTaaJ: the BIOS loader's assembler runs there

[The entry](journal/334-ports-nasm.md)

Start: `make run64` (the run disk has nasm and ndisasm)

| Type | You should see |
|---|---|
| `nasm -v` | `NASM version 3.01 compiled on ...` |
| `nasm -hf` | NASM's help, and its output formats (bin, elf32, elf64, ...) |

Automated: `make nasm64-test aarch64-nasm-test` (`nasm on TheTaaJ (x86_64) assembled the BIOS loader: all 7 files byte for byte as on the host`).

---

## 335 · patch: a diff applied, on TheTaaJ

[The entry](journal/335-ports-patch.md)

Start: `make run64`

| Type | You should see |
|---|---|
| `write a.txt one` | (nothing) |
| `write b.txt two` | (nothing) |
| `with readonly diff -u a.txt b.txt > ab.diff` | `diff exited with code 1` (the files differ; the diff is in ab.diff) |
| `with files patch -i ab.diff a.txt` | `patching file a.txt` |
| `cat a.txt` | `two` |

Automated: `make tools-check` (with GNU patch on the host), `make tools64-test`.

---

## 336 · Rust's std on TheTaaJ

[The entry](journal/336-std-1.md)

Start: `make run64`, after `make std64-test` (which puts `rusthello` on its test disk; for the run disk: `make rusthello64`, then `tfstool put build/run64.disk bin/rusthello build/rust-taaj/rusthello-x86_64`)

| Type | You should see |
|---|---|
| `with programs rusthello` | `[rusthello] 23 checks, all passed` |
| `rusthello where` | `/` |

Automated: `make std64-test aarch64-std-test`; `make rust-std` makes the toolchain (`tools/build-std.sh`).

---

## 337 · Panics that unwind, in Rust and C++ alike

[The entry](journal/337-std-2.md)

Start: `make run64`, after `make std64-test` (rusthello on its test disk; for the run disk: `make rusthello64`, then `tfstool put build/run64.disk bin/rusthello build/rust-taaj/rusthello-x86_64`)

| Type | You should see |
|---|---|
| `with programs rusthello` | `[rusthello] 28 checks, all passed` |
| `cxxlib` | `c++: 67 checks, all passed` |

Automated: `make std64-test aarch64-std-test cxx64-test aarch64-cxx-test`.

---

## 338 · keyd's lines after the shell's prompt

[The entry](journal/338-keyring-test-2.md)

No change to what a person sees; `make aarch64-keyring-test`.

---

## 339 · One shell language: the keyboard's shell reads sh (J82)

[The entry](journal/339-shell-1.md)

- Lines typed into the keyboard's shell are sh now: `;` ends a command, `(` starts a subshell, `*`, `?` and `[` are wildcards, `$` expands, `#` starts a comment, quotes are removed. A test that types such text as data (C source into `write` or `append`) quotes it - `make-test.sh` and `libc-make-test.sh` do.
- The shell's messages for mistakes are sh's: a syntax error ("sh: ..."), "cd: too many arguments", "NAME: not found" with `$?` 127. `EXPECT_CD`, `EXPECT_QUOTE`, `EXPECT_REDIR`, `EXPECT_PIPE` and `EXPECT_JOBS` in the Makefile expect them.
- `boot64-test` (and the AArch64 and UEFI boots with the same keys) checks the language: `$(...)`, `for`, `if`, `$?`, a wildcard, and Ctrl+C stopping a `while` loop ("stopped (Ctrl+C)"). Where the disk has `/bin/sh` (C_KEYS), a compound command after a `|` and a builtin in the background.
- A program started at the keyboard is given no environment yet: `export X=1; prog` is refused by name.

---

## 340 · LLVM 23 on TheTaaJ, for rustc

[The entry](journal/340-llvm-23b.md)

Start: `make run64`, after `make llvm-put` (clang, ld.lld and LLVM's tools on the run disk)

| Type | You should see |
|---|---|
| `clang --version` | `TheTaaJ clang version 23.1.5`, `Target: x86_64-unknown-taaj` |
| `with programs clang @cflags @lflags libc/programs/chello.c lib/libc.a -o chello3` | (nothing; then `chello3` says hello) |

Automated: `make llvm64-test clang64-test cxx64-test`; AArch64's LLVM tests run alone (`make aarch64-clang-test`), J110.

---

## 341 · termios: a C program sets the terminal's modes and asks its size (J85)

[The entry](journal/341-shell-2.md)

- `ctty`, on every disk with C programs: `boot64-test`'s C_KEYS type "a", Ctrl+C and Tab to it once it says it is raw (`see:ctty: raw`), and expect "ctty: keys 61 03 09" - Ctrl+C read as a key, not a signal.
- libc-test's `api/termios` is in the conformance baselines as passing.

---

## 342 · A pager, and help a command at a time (J48)

[The entry](journal/342-shell-3.md)

- `less`, on every disk with C programs (C_PROGRAMS, not C_TOOLS: the tools are compared with the host's, and a pager has no host twin to compare with): `boot64-test`'s LESS_KEYS page `long`, search "150", go to the end and quit, each key once the screen before it is drawn (`see:`); the expectations are the three status lines.
- `help less` and `help nosuch` (EDIT_KEYS): the entry's first line, and "help: nothing on nosuch - help lists the names".

---

## 343 · httpd and fileman, started in another directory, looked for their files there (whole-paths)

[The entry](journal/343-whole-paths.md)

- `http64-test` and `edit64-test` (and their AArch64 twins) start `httpd` and `fileman` in a directory other than the root.
- By hand: `cd bin`, then `httpd`: it must say `httpd: serving /www on port 80`, and a browser on the host, at the machine's address, must get the site.

---

## 344 · The vector registers kept per thread: XSAVE (sched-6)

[The entry](journal/344-sched-6.md)

- `vector64-test` (new, in `make test64`): `vector.c` on QEMU's usual CPU (no XSAVE: "x87 SSE, by FXSAVE", and vector finds no AVX) and on `-cpu max` (XSAVE with AVX - under KVM the host's CPU, under TCG QEMU's): 8 threads keep all sixteen YMM registers across 300 switches each, and 20 SIGALRM handlers that use AVX leave the interrupted code's YMM registers alone.

---

## 345 · An event being written was counted lost by `trace`; the kill test's kills landed in logd's writes (trace-read)

[The entry](journal/345-trace-read.md)

- `abi::trace`'s host test `an_event_being_written_is_read_next_time_not_lost`; `trace64-test` and `profile64-test` read the rings this way.
- `kill64-test` stops `auditd` and `logd` before its disk sets: each disk's summary should say "3 tried again".

---

## 346 · PCI on AArch64: bridges, messages through GICv3's ITS, and I/O ports; DMA memory uncached for devices that do not see the caches (arch-k207)

[The entry](journal/346-arch-k207.md)

- `aarch64-pci-test`: AHCI behind a root port, NVMe behind a switch; their buses (`01:00.0`, `03:00.0`) and the kernel's count of bridges are checked.
- `pci.rs`'s host tests `bridges_are_numbered_...` and `bridges_past_the_last_bus_...`.
- `aarch64-its-test` (new): the same machines on a GICv3, every driver's messages through the ITS as LPIs; no message refused.
- `aarch64-pci-test` (and its two variants): a fourth machine, a legacy-only virtio disk behind a root port, driven through I/O ports mapped as memory (ports at 0x1000).
- `pci.rs`'s host test `io_bars_behind_bridges_get_a_page_each_...`.

---

## 347 · rustc on TheTaaJ

[The entry](journal/347-rustc-1.md)

Automated: `make rustc64-test` (the first build of rustc takes about half an hour and 15 GB; the host needs rustup's 1.100.0 with `x86_64-unknown-none`: `rustup toolchain install 1.100.0 --target x86_64-unknown-none --profile minimal`).

---

## 348 · Upstream's code numbered at a merge, and a test that depended on rust-src

[The entry](journal/348-fix-rustc-patch.md)

Automated: the night test (`llvm64-test`, `clang64-test`, `rustc64-test` among the rest).

---

## 349 · Secure Boot's second half and measured boot (boot-4, K107)

[The entry](journal/349-boot-4.md)

- `make secureboot64-test`: the four boots, logs in `build/secureboot64/boot-*.log`.
- `make aarch64-secureboot-test`: the same four on AArch64 (AAVMF, emulated), logs in `build/secureboot-a64/boot-*.log`.
- `tools/kernel-sign check build/keys/kernel.key.pub build/iso64/kernel/kernel.elf`: exit 0.

---

## 350 · Five-level paging, and AArch64's bigger pages (arch-k205, K205)

[The entry](journal/350-arch-k205.md)

- `make la57-64-test`: logs `build/la57-64.log` (BIOS) and `build/la57-64-uefi.log` (UEFI), emulated, about 2 minutes each.
- `aarch64-test`: four new boots, logs `build/aarch64/pages-16k.log`, `pages-16k-el2v3.log`, `pages-64k.log` and `pages-64k-el2v3.log`. Each is the whole boot check, four CPUs, plus `[memory] page tables of 4 levels (AArch64), pages of 16 KiB` or `of 3 levels ... 64 KiB`. 16 KiB runs on QEMU's `max` CPU; 64 KiB runs on the cortex-a72 and on `max`. The two images are built by the script (`Image-pages-16k`, `Image-pages-64k`).
- The `[memory]` line now ends with the page size, `, pages of 4 KiB` on every other boot. `la57-64-test`'s checks match its start.

---

## 351 · What boot-4's test64 found: a self-test that judged a busy machine, and sound behind the disk (test-day-fixes-2)

[The entry](journal/351-test-day-fixes-2.md)

- For the night: the whole test64. The wake-up line now ends `N rounds with a CPU idling`. `audio64-test` must hear the four tones.
- Lesson of the day: a failed run's logs are copied before any rerun. The first failed `audio64.log` was overwritten by a passing rerun, and with it the guest's side of the failure.

---

## 352 · A voice, and the screen reader (desktop-2, K127)

[The entry](journal/352-desktop-2.md)

- `make speech64-test` writes these logs:
  - `build/speech64.log`: `say: N ms at 22050 Hz, played`, `[display] screen reader on`, `[term] window 1: screen reader on`, `[speaker] said: N ms`;
  - `build/speech64.log.wav`: play it on the host to hear the voice;
  - `build/speech64.log.voice`: `speech-wav.py`'s utterances and median pitch.
- By hand: `make run64 RUN_SOUND=pa` (new: a sound card that plays on the host's speakers, by QEMU's PulseAudio driver, which WSLg has; `alsa` or `pipewire` elsewhere), then Ctrl+Alt+S or `display reader on`, then Alt+Tab, Ctrl+Escape, or type in the terminal. Without `RUN_SOUND` there is no card, as before.
- `say Hello, world.`
- `cd speech && cargo run --example wav -- /tmp/x.wav "any text"` on the host.

---

## 353 · Checks before the night: room on the test disks, and a branch's own parts (night-checks)

[The entry](journal/353-night-checks.md)

- `flock /tmp/taaj-test64.lock tools/queue-check.sh`, in a branch's tree with main merged in: ready-check, then the parts it lists, then "queue-check: passed - ready for the night queue".
- `python3 tools/touched-parts.py`: the parts, and why each.
- A test disk with too little room stops `make` where it is made: "FAIL: disk-room: ... has N blocks free".

---

## 354 · TheTaaJ, explained: a book of everything built so far

[The entry](journal/354-documentation.md)

Documentation only: no code changed. Read `documentation/README.md` and follow a chapter's "See it work" commands. The night test runs the usual `make test64`.

---

## 355 · The layers on one page, and the stale lines the book found

[The entry](journal/355-docs-fixes.md)

No code changed: comments in three source files and one header, the rest is Markdown. The night test's builds compile the touched files.

---

## 356 · Moving by words at the shell's prompt (word-move)

[The entry](journal/356-word-move.md)

- `make kernel64-test` runs the host tests of `lineedit`, `input` and `gui`.
- `boot64-test` and the AArch64 boots type the word movement line: "wm abc de" is expected in the log.

---

## 357 · Packages kept whole and shown read-only at /system: packagefs (pkgfs-1)

[The entry](journal/357-pkgfs-1.md)

- `make packages64-test`: "packages64-test passed". Its logs are `build/packages64.log.x86_64` and `.aarch64`.
- On TheTaaJ: `pkg add FILE.pkg`, `pkg list`, `pkg remove NAME`; `ls /system`.

---

## 358 · Attributes: small typed values kept with a file, TaajFS version 10 (attrs-1)

[The entry](journal/358-attrs-1.md)

- `make attrs64-test`: "attrs64-test passed". Its logs are `build/attrs64.log.x86_64` and `.aarch64`, with the disks' `fsck`, `attrs` and `ls` beside them.
- On TheTaaJ: `attr set -t int32 FILE rating 5`, `attr FILE`, `attr get FILE rating`, `attr rm FILE rating`. In C: `#include <sys/xattr.h>`.
- On the host: `tfstool attrs IMAGE PATH`, `tfstool setattr IMAGE PATH NAME TEXT`.

---

## 359 · No conflict markers left by a merge (merge-marker-check)

[The entry](journal/359-merge-marker-check.md)

- **Host:**
  - `sh tools/marker-check-test.sh ~/scratch-taaj/marker-check`: 13 cases, all ok. It makes its own scratch repositories, with a submodule. The cases:
    - a clean tree, with near-markers that are not markers;
    - a merge in conflict, in git's form and in diff3's;
    - the rows driver's conflict, kept both as `boot-arch-join` did (bug 1), and the same file resolved properly;
    - a marker not staged, and one staged;
    - a marker in a submodule;
    - an allow-list by path and by glob;
    - untracked and binary files, which are not read;
    - not a repository (status 2).
  - `markers_left()` of `night-test.py`, loaded with `TREE` set to the scratch repository: `''` when clean, the line and its count with a stray `=======`.
  - `python3 tools/marker-check.py` on this branch (TheTaaJ, TheKernel, TheBootloader): status 0, 0.8 s.
  - `python3 tools/ready-check.py`: ready.
- **No boot:** tooling only. Its first real run is the night runner's next merge step.

---

## 360 · Night batches: merge-item.py --batch, journal-check, the runner (night-batch-tools)

[The entry](journal/360-night-batch-tools.md)

- **Host only.** `sh tools/merge-item-test.sh SCRATCH` (scratch repositories under `~/scratch-taaj`):
  - A to D, one entry: clean, TheKernel refused, TheTaaJ refused, run again;
  - E to G, a batch: three stacked entries with TheKernel and TheTaaJ lines; TheTaaJ refused then run again; an entry named as a numbered one refused.

  Every check yes; about a minute.
- `python3 tools/journal-check.py`, `python3 tools/ready-check.py` (this branch: a batch of 2), and `python3 tools/lanes-check.py` pass.
- `tools/queue-check.sh` under the test64 lock, as the coordinator asked.
- Boot tests for the night: none of their own (tools only). Tonight's first batch exercises `night-test.py`'s batch path and `merge-item.py --batch`. This branch itself is merged with `merge-item.py --batch`: two entries, `merge-marker-check` and this one.

---

## 361 · The night runner survives GitHub dropping it; queue-check runs the tests that type a changed program (night-checks-2)

[The entry](journal/361-night-checks-2.md)

How each fix was checked (the Bugs section above has the evidence):
- `NETWORK_FAILED` (`tools/night-test.py`): checked in Python against the compiled pattern. It matches the night's exact message, "Connection to github.com closed by remote host.", and does not match "Permission denied (publickey)", where the runner must stop at once.
- `tools/touched-parts.py`'s fourth reason: run on shell-4b's original change (only `libc/src/sh.rs` and `sh_system.rs`), it chooses pipe64-test and aarch64-pipe-test, whose `pipe-test.sh` types `sh`. On a change to `httpd` it chooses kill64-test, lossy64-test, aarch64-lossy-test, http64-test and aarch64-http-test.
- The night runner: the next night run uses this copy (`~/.cache/taaj-night/night-test.py`). A dropped ssh connection should give "the network failed ... again in 60 s" and a retry, not a traceback.

---

## 362 · The night's master order (night-order)

[The entry](journal/362-night-order.md)

- **The trial:**
  - batch 1 merged: kernel checks for x86-64 and AArch64, 354 kernel host tests, 64 `abi` tests, `user`, `libc`, `lanes-check.py`, `marker-check.py`;
  - batch 2 merged (plus `cat-stall-3`, `shell-glob-1`, `shell-4b`): kernel checks for four CPUs, 489 kernel host tests, 73 `abi` tests, `user` (only `play.rs`'s known warning), `libc`, `lanes-check.py`.
- **No boot:** each batch's boot tests are listed in `order.md`.

---

## 363 · A cheaper save of the vector registers at a switch: xsavec64 (sched-15, K254's next step)

[The entry](journal/363-sched-15.md)

Host tests in the day (boot tests run at night):
- `cargo test --lib` (kernel64, the host's triple): 336 passed, 3 of them new, and 1 ignored (the timing):
  - `the_cpu_decides_the_instruction_and_the_parts`: no XSAVE, XSAVEC, XSAVEOPT alone (not used), AVX-512 all or none, no AVX.
  - `block_sizes_and_new_threads_headers`.
  - `xsavec_round_trip_on_the_host`: ymm1 = 1, 2, 3, 4 saved, cleared and restored whole. XCOMP_BV names the compacted form. After `vzeroupper` the AVX part is marked initial and not one of its 256 bytes is written. Here the host's compacted size was 848 bytes for XCR0 0x7.
  - `xsave_against_xsavec_on_the_host` (`--ignored --nocapture`): the timing above.
- `cargo check --release`, x86_64 and AArch64: clean. The kernel was built once (in a sweep slot), and `llvm-objdump` shows `xsavec64` in `switch_context`.

**Boot tests for the night:**
- `vector64-test`, both boots: `by FXSAVE` on QEMU's usual CPU, and `by XSAVEC` on `-cpu max` under KVM (the host has XSAVEC). Under TCG it is `by XSAVE` or `by XSAVEC`, depending on QEMU's model. The YMM checks must pass.
- `smp64-test` and `schedbench64-test`: compare the switch line with main's.

---

## 364 · A kernel thread's vector registers neither saved nor loaded at a switch (sched-16, K254)

[The entry](journal/364-sched-16.md)

Host, in the day:
- `cargo check --release` of kernel64, x86_64 and AArch64: clean.
- `cargo test --lib` (kernel64, the host): 336 passed, 1 ignored (the switch itself is in the kernel binary, not the library: its checks are the boot tests below).

**Boot tests for the night:**
- `boot64-test` and `aarch64-boot-test`: `cfloat`'s four copies, 30,000,000 rounds each with "0 wrong", preempted onto CPUs that idle between them. This is the check that a program's registers survive switches through kernel threads;
- `vector64-test` (sched-15's: AVX values kept across switches, under KVM's `-cpu host`), `thread64-test`, `smp64-test` and `aarch64-smp-test` (AArch64's `switch_round_trip` among the self-tests);
- `schedbench64-test`: the switch and wake times, before (`sched-15`) and after, for this journal.

---

## 365 · Groups of processes sharing one share (sched-17, K100)

[The entry](journal/365-sched-17.md)

Host, in the day:
- `cargo test --lib` (kernel64, the host): three new tests.
  - `a_group_of_processes_gets_what_one_thread_gets`: 3 processes × 2 busy threads in one group, against 1 thread, on one CPU for 12000 ticks. The ratio must be within 0.8-1.25, and each process 25-42 % of the group's time.
  - `a_process_counts_in_its_group_while_one_of_its_threads_runs`: the counts and the product, three levels deep, capped.
  - `a_groups_count_is_exact_after_racing_changes`: 8 host threads, 20000 up/downs each on 4 processes of one group; afterwards the group counts exactly the 2 processes left runnable.
- Results: 336 passed, 0 failed (the 65 `sched::` tests included, the three new ones among them); `cargo check --release` of kernel64 for x86_64 and AArch64: clean.

**Boot tests for the night:**
- `thread64-test` (its `share (K100)` line: processes are still in no group of processes, so nothing may change);
- `smp64-test`, `aarch64-smp-test` and `schedbench64-test`: the scheduler's paths, with one more load per tick.

---

## 366 · Groups of processes made and handed over: SCHED_GROUP_CREATE and startup's GROUP (sched-18, K100)

[The entry](journal/366-sched-18.md)

Host, in the day:
- `cargo test --lib` (kernel64, the host): 337 passed, including `a_child_handed_no_group_goes_beside_its_starter`. `cd kernel/abi && cargo test`: 63 passed (with `a_run_with_a_group_is_still_a_program`); `protocols`: 41 passed.
- `cargo check --release` of kernel64 for x86_64 and AArch64: clean. `user`: `cargo check` clean.

**Boot tests for the night:**
- `thread64-test`: its `share (K100)` line. Processes started by the shell now go beside it, in no group (it is at the top), so the 3-threads-to-1 result must not change.
- `boot64-test` and `aarch64-boot-test`: every program started at boot passes through the new group check.
- A group test, with init's step: a job of 3 busy processes in one group against 1 busy process, about 1 : 1.

---

## 367 · init's services and sessions groups, the shell's job groups (sched-20, K100)

[The entry](journal/367-sched-20.md)

Host, in the day:
- `cargo check --release` of `user` (`init`, `shell`, every program) for x86_64, and of `init` and `shell` for AArch64: clean.
- `protocols` (`cargo test`, which decodes init's requests): 41 passed. `kernel/abi`: 63 passed.
- The group moved to `flags` (2026-12-11): `kernel/abi` 64 passed (the new combination test among them); `protocols` 41 passed (the GROUP case among them); `make idl-check` passed; `cargo check --release` of `user` (x86_64 and AArch64) and of `libc`: clean.

**Boot tests for the night:**
- `boot64-test`, `boot64-uefi-test`, `aarch64-boot-test`: every service and the shell now start with a group handle as their last. Any service that counts its startup handles would show here.
- `thread64-test`: its `share (K100)` line. `threadcheck share 3 &` and `threadcheck share 1` are now two jobs, each in a group of its own, so it must still come out 1 : 1.
- `kill64-test` (services stopped and started again: each new start makes a new group, and the old one goes with its process), `screen64-test` and `gui64-test` (terminals as sessions), `pipe64-test` and `make64-test` (a pipeline's programs in one job group; make's compilers through libc, in groups under "sessions" until mailbox 159 is done).
- The whole `make test64`, as for any change to init. Since the group moved to `flags`, every program started through init uses the three-byte header: `boot64-test` and `pipe64-test` fail at once if any writer was missed. `thread64-test`'s `share (K100)` line shows that a job's group still arrives.

---

## 368 · Overflow checks in the kernel's release build (sched-19, K277)

[The entry](journal/368-sched-19.md)

Host, in the day:
- `cargo build --release` for x86_64 and AArch64: clean (the sizes above).
- `cargo test --lib` (kernel64): unchanged, since it always had the checks (the debug profile).

**Boot tests for the night:**
- **The whole `make test64`.** This change touches every arithmetic operation in the release kernel, so every boot is its test; any `panicked at ... attempt to ... with overflow` is this item's finding.
- `schedbench64-test`, against main's numbers, for the cost.

---

## 369 · Spectre v1 gadgets in the system-call paths: surveyed, masked, and checked for (sched-21, K278)

[The entry](journal/369-sched-21.md)

Host, in the day:
- `cargo test --lib` (kernel64): 336 passed, including the new `nospec::tests` (2) and `cap::tests::a_handle_past_the_table_is_no_handle_even_masked`.
- `cargo check --release` of kernel64 for x86_64 and AArch64: clean. The two dispatchers were disassembled as above.
- `python3 tools/nospec-check.py`: every call below CALLS_LIMIT; 10 reviewed sites, no new one.

**Boot tests for the night:**
- `ipcbench64-test`: the round trip before (main) and after, for this journal. Every handle lookup now has the mask.
- `basics64-test`, `handles64-test` and `boot64-test`: every call goes through the masked dispatcher.
- `aarch64-test`: the AArch64 dispatcher and its CSDB.

---

## 370 · CPUs past 64 named by programs: SCHED_AFFINITY with a buffer (sched-22, K258)

[The entry](journal/370-sched-22.md)

Host, in the day:
- `cargo test --lib` (kernel64), the new tests:
  - `smp::tests::a_cpu_set_goes_to_bytes_and_back`: the byte order; a long buffer's bits past 256 ignored; a short one; zeros past the set on get;
  - `smp::tests::a_get_that_cannot_hold_every_cpu_is_refused`: 8 bytes for CPUs 1 and 70 refused, nothing written; 9 enough; on 64 CPUs, CPU 70 is not there and 8 are enough; "every CPU" on 96 needs 12; an empty buffer refused;
  - `smp::tests::a_programs_affinity_names_a_cpu_there_or_is_refused`: CPUs not there ignored; none there refused; an empty buffer refused; the old mask's CPUs 0-63 the same set;
  - `sched::tests::a_thread_kept_to_a_cpu_past_64_runs_only_there`: 70 CPUs, a thread kept to CPU 65 runs only there, the old mask reads 0, moved to CPUs 3 and 66 it leaves 65.
- `make kernel64-test`: passed, 1572 tests (the kernel library 336, run again after the last edit); with the short-get fix the kernel library's 337.
- `make libc64`, and `clib.c` and `schedbench.c` compiled with `-Wall -Wextra -Werror` for x86-64 and AArch64 against the new `sched.h`.
- `cargo check --release` of kernel64 for x86-64 and AArch64; clippy: no new warning (41 before and after).
- `python3 tools/lanes-check.py`: passes.

**Boot tests for the night:**
- `libc64-test` (`clib`): the new checks:
  - CPU 100 alone gets EINVAL;
  - CPUs 0, 100 and 1023 give CPU 0, read back;
  - an 8-byte set means CPU 0;
  - a get of 0 bytes gets EINVAL;
  - kept to CPU 8 (on 9 CPUs or more), a 1-byte get gets EINVAL.
- `aarch64-test` and `libc-aarch64-test`: the same on AArch64.
- `schedbench64-test`: `pthread_setaffinity_np` with the wider `cpu_set_t`.
- **A 96-CPU AArch64 boot** (QEMU `virt`, `-smp 96`, emulated): a thread kept to CPU 80 through `sched_setaffinity` runs there (its `sched_getcpu`), and reads back as CPU 80 alone. This needs a small test program, written with K258's measurements; listed here so that it is not forgotten.

---

## 371 · Futexes in shared memory (sched-7, K211)

[The entry](journal/371-sched-7.md)

- `make thread64-test` (and `aarch64-thread-test`):
  - `threadcheck` maps one memory object twice. A thread sleeps on the first word through one mapping and is woken through the other by `futex_wake_shared`, while a private wake there finds nobody; then a shared wait's deadline. It prints `threadcheck: a futex word met through two mappings of one object, all passed (K211)`.
  - `threads` checks the new attributes, and 4 threads on a process-shared mutex, condition and semaphore (8000 additions exact, a broadcast, a semaphore posted 4 times) in `threads: N checks, all passed`.

---

## 372 · Robust mutexes between programs: the kernel walks a dying thread's list (sched-23, K211)

[The entry](journal/372-sched-23.md)

Host, in the day:
- `cargo test --lib` (kernel64), the seven `robust::tests`:
  - `the_mutexes_a_dying_thread_owns_are_marked_and_a_waiter_woken`;
  - `a_word_owned_by_someone_else_is_never_touched`: another's, another's waited on, an owner-died one, another's inconsistent; `owner_of`'s low bits; a free word is nobody's;
  - `a_loop_in_the_list_ends_the_walk`: two entries pointing at each other, one at itself, two naming one word;
  - `an_over_long_list_is_walked_to_the_limit_only`: 2058 entries, 2048 marked, the rest untouched, reads bounded; exactly 2048 is whole;
  - `a_bad_pointer_stops_the_walk_after_what_came_before`: an entry not mapped, not aligned, a word not mapped or not aligned, the entry's second half, the head or its second half;
  - `the_pending_slot_is_marked_if_owned_and_woken_if_let_go`: being taken, being let go, taken by another, pending and on the list, after a bad list, a pending word not mapped;
  - `an_empty_list_changes_nothing`.
- `make kernel64-test`: passed, 1576 tests (the kernel library 340).
- `cargo build --release` of kernel64 (x86-64) and `cargo check` (AArch64); `make libc64` and `cprogs-aarch64` (its C library and C programs); `threadcheck` for both CPUs; clippy: nothing new in the files touched.

**Boot tests for the night:**
- `thread64-test` and `aarch64-thread-test`:
  - `threadcheck: robust lists walked as their threads ended - owned words marked, a waiter woken, another's word kept, a loop and a bad pointer survived (K211)`, through two mappings of one object;
  - the kernel's `robust list ended Loop (1 marked)` and `ended BadPointer (1 marked)`;
  - `threads`' robust and process-shared checks, with the new owners and the pending slot.
- `libc64-test` (`clib`), and every program with mutexes: a mutex's owner is now the kernel's thread number.
- Once J57 is merged with this: a program holding a shared robust mutex that execs, and one killed holding one, each with a second program waiting that gets EOWNERDEAD. This needs a two-program test, written with the exec hook.

---

## 373 · The smp self-test says which CPU was missing, and whether it was stuck or late (smp-selftest)

[The entry](journal/373-smp-selftest.md)

- `smp64-test` and `aarch64-test` (smp4, smp8): the smp self-test's line must say `threads ran on all N CPUs at once`. A line `[selftest] smp: ... late, not stuck` before it means a CPU came after 2 s: look at the host's load at that time.

---

## 374 · A program's start taken apart, and big tools' load timed (spawn-1, K212 step 1, K265)

[The entry](journal/374-spawn-1.md)

- `make schedbench64-test` (1, 2 and 4 CPUs): `schedbench: spawn steps: find N us, read N us, call N us (init and kernel at least N us), call to waitpid N us; with a pipe: call N us, to the child's main N us, exit to waitpid N us (medians of 20; the file N KiB)`, and a table row "... find/read/init and kernel/to waitpid - piped: to main/exit to waitpid".
- By hand, on TheTaaJ: `with programs schedbench load /clang --version` - the file's size, `read()` and mapped times, and how long the start and the run took.

---

## 375 · The user's items of 2026-12-09 in TheJat-WSL's lanes (lanes-1)

[The entry](journal/375-lanes-1.md)

- `python3 tools/lanes-check.py`: "every open item is in one lane", with 147 rows in 14 lanes. `tools/touched-parts.py` names only boot64-test and aarch64-test, which it names for every branch. They were not run: this branch changes no code, and the tree they would boot is spawn-1's.

---

## 376 · trap, alias, the rest of POSIX's builtins, local and pipefail (sh-1)

[The entry](journal/376-sh-1.md)

- `make libc-test`: "58 passed" for `sh.rs`.
- `make pipe64-test` and `make aarch64-pipe-test`: "pipe64-test passed", "aarch64-pipe-test passed"; the `posix` part of the log has the lines above, and `"sh" exited with code 4`.

---

## 377 · printf's octal escapes as bytes, and rename's documentation as it is (sh-fixes-1)

[The entry](journal/377-sh-fixes-1.md)

- `rustc --edition 2021 --test libc/src/sh.rs -o sh-test && ./sh-test printf`: the tests pass.
- On TheTaaJ, from `sh`: `printf '\303\251\n' | od -c` shows the two bytes of é.

---

## 378 · A command substitution keeps its bytes (sh-fixes-2)

[The entry](journal/378-sh-fixes-2.md)

- Run on TheJat-WSL, 2026-12-10, one at a time under `/tmp/taaj-test64.lock`: pipe64-test passed, aarch64-pipe-test passed, boot64-test passed, aarch64-test "all passed".
- `make libc-test` (or `rustc --edition 2021 --test libc/src/sh.rs -o libc/target/sh-test && libc/target/sh-test`).
- On TheTaaJ: `x=$(printf '\377'); printf '%s' "$x" > f` writes a file of one byte, FF.

---

## 379 · A round trip taken apart, and a call's handle looked up once (ipc-fast-1)

[The entry](journal/379-ipc-fast-1.md)

- `cd kernel/abi && cargo test`: "63 passed". `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu`: "333 passed".
- `make ipcparts64-test`: "ipcparts64-test passed", with the table in `build/ipcparts64.log.summary` and the line `ipcbench: a call and a send with a receive gave the same answers, 0 to 16 bytes, and the same refusals` on all four machines.
- `make boot64-test aarch64-test` (from `tools/touched-parts.py origin/lanes-1`): "boot64-test passed", "aarch64-test: all passed".
- `make ipcbench64-test`: "ipcbench64-test passed". `channel_call median 4982 ns` on the PC with 1 CPU.
- `make thread64-test`: "threads on TheTaaJ (x86_64): 59 checks of pthreads on 4 CPUs passed"; "thread64-test passed".
- `make pipe64-test aarch64-pipe-test`: "119 checks of pipes, file actions, system, sh, popen and the environment passed" on both.
- `make kill64-test smp64-test trace64-test aarch64-trace-test`: each "... passed". The trace tests show the new kinds `ipc` and `return`, and the usage line has `[-c]`.
- Each test was run alone under `flock /tmp/taaj-test64.lock`, after the fast path's commit.

---

## 380 · A wait whose deadline is gone answers at once (portwait-1)

[The entry](journal/380-portwait-1.md)

- `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu`: "337 passed", including the four `waits::tests`.
- `make boot64-test aarch64-test` (from `tools/touched-parts.py origin/ipc-fast-1`): "boot64-test passed", "aarch64-test: all passed". At boot, `echoc` checks `port_wait` with the deadline now: "a port with nothing ready", "bound again, still ready, named again", "an empty channel named".
- `make ipcparts64-test`: "ipcparts64-test passed", with `ipcbench: with its deadline gone, a ready port gave its key, an empty one and an empty channel timed out` on all four machines, traced and untraced.
- `make thread64-test` (futex waits, with and without deadlines): "thread64-test passed".
- `make pipe64-test aarch64-pipe-test kill64-test smp64-test fsbench64-test`: each "... passed".
- Each test was run alone under `flock /tmp/taaj-test64.lock`, after the kernel's commit `114a631`.

---

## 381 · A sandbox-escape fuzzer, and Linux's bug kinds checked against TheTaaJ (escape-1)

[The entry](journal/381-escape-1.md)

From the root of TheTaaJ, put `escape` on the disk that `make run64` boots, then boot:

```
make run-disk
tools/tfstool-rs/target/release/tfstool put build/taaj-disk.img escape user/target/x86_64-unknown-none/release/escape
make run64
```

Then:

| Type | You should see |
|---|---|
| `with programs escape 5 5` | `escape: 5 children, 5 rounds each, seeds 1 to 5`, then `escape: 10 touches of the kernel's memory, each a fault` and `escape: done - 5 sandboxed programs, ... probes, 0 escapes, 0 odd` |
| `with programs escape 5 5 random` | Different seeds, and the same `done` line |
| `escape` | `escape: it starts programs: run it as `with programs escape`` |
| `echo still here` | `still here` |

The kernel's log (the serial port) has no `ESCAPE` line.

Automated: `make escape64-test`, `make aarch64-escape-test` (both in `make test64`).

---

## 382 · A soak test, faults at random moments, and the same faults on Linux (soak-1)

[The entry](journal/382-soak-1.md)

- New tests, not in test64 (minutes to hours each): `make soak64`, `make faults64` and `make linux-faults`. They were run tonight as above.
- `python3 tools/touched-parts.py origin/lanes-1` names boot64-test and aarch64-test, which it names for every branch. Both were run under the lock, one after the other: "boot64-test passed" and "aarch64-test: all passed".

---

## 383 · settingsd's log leaves out private values (settings-private-1)

[The entry](journal/383-settings-private-1.md)

- `cd servicefile && cargo test`.
- Run on TheJat-WSL, 2026-12-10, one at a time under `/tmp/taaj-test64.lock`: boot64-test passed; aarch64-test "all passed".
- On TheTaaJ, after term-18: changing a pane's directory logs `[settings] terminal.directory.N=(N bytes, private)`.

---

## 384 · posix_spawn sends a group of processes (spawn-group-1, K100)

[The entry](journal/384-spawn-group-1.md)

- `make basics64-test`: the group and handle checks are in `children_checks`. If the handle count differs, look for an early return in `ask_init` that does not close `given`.
- `make pipe64-test` and `make tcc64-test`: many spawns each, with and without descriptors.

---

## 385 · Ninja on TheTaaJ (ninja-1)

[The entry](journal/385-ninja-1.md)

- `make libc-test`: "unix: 326 checks, all the same as the host's or as POSIX says".
- `make ninja64-test`: "ninja64-test passed". `make aarch64-ninja-test`: "aarch64-ninja-test passed".
- `make basics64-test`, `make aarch64-basics-test`: "basics: N checks, all passed".

---

## 386 · Git on TheTaaJ: upstream git 2.56.1, built for it, making repositories any git reads (git-1, K260 first step)

[The entry](journal/386-git-1.md)

Automated: `make git64-test` (the host needs git; the first build
downloads git-2.56.1.tar.xz, 8 MB, into `host-tools/`).

---

## 387 · The night's batch 3, its test failures fixed (night-b3)

[The entry](journal/387-night-b3.md)

Run here, in `~/scratch-taaj/b3fix/wt`, under the test lock after the runner's run ended:

To be filled in after the runs below. The tests run: `escape64-test`, `aarch64-escape-test`, `ab64-test`, `keyring64-test`, `aarch64-keyring-test`, `ahci64-test`, `nvme64-test`, `usb64-test`, `aarch64-pci-test`, `languages64-test`, `aarch64-tcc-test`. The runner then tests the whole of `make test64` again.

## Risks

- Every test disk is 4 MiB bigger, and so is each copy a test makes of it (usb-test makes nine). They are in `build/`, not in `/tmp`.
- `escape` no longer probes `FUTEX_WAIT_SHARED` at random. It never probed the other waits either. A shared futex is no handle, so this probe could not find an escape.

---

## 388 · Where a boot's time goes, again, and the self-tests only when asked for (boot-5, K259 steps 1-2)

[The entry](journal/388-boot-5.md)

- `make boot-timeline`: the three tables' rows (BIOS, UEFI, UEFI with `selftest=quick`), each with the loader, kernel, self-tests, boot done, desktop, services and shell. The quick row's shell should be about 2.3 s under KVM, the others 7-8 s.
- `python3 tools/boot-timeline.py build/image64.iso --disk build/boot-timeline.disk`: one BIOS boot, every line stamped, the biggest gaps, each self-test's time and each service's first line.
- `make boot64-test boot64-uefi-test smp64-test aarch64-test`: pass, as before (the default boot runs every self-test).

---

## 389 · What the system is and runs on: sysinfo, lsdev and an About page (sysinfo-1, K227)

[The entry](journal/389-sysinfo-1.md)

Start: `make run64`

| Type | You should see |
|---|---|
| `sysinfo` | `TheTaaJ 0.6 (x86_64), built` the day; the commits; `booted by TheTaaJBoot (BIOS)`; `Machine QEMU Standard PC ...`; `firmware SeaBIOS, ...`; the CPU, its cores and caches; memory, uptime, the disk's controller `driven by blk` |
| `lsdev` | one line per PCI function, `00:00.0  8086:1237  Intel host bridge  -` first; the disk, network card and display with their drivers; `N PCI functions, M with a driver running` |
| `sysinfo` with QEMU's `-smbios type=2,manufacturer=M,product=P` | `  board        M P` under `Machine` |
| `settings`, then "About this system" | the same in the window; "Back" returns to the settings |

Automated: `make sysinfo64-test` (BIOS and UEFI), `make aarch64-sysinfo-test`; `cargo test` in `kernel/abi` (machine) and `make kernel64-test` (smbios); `make ahci64-test nvme64-test usb64-test aarch64-pci-test` for the 16 MiB disks.

---

## 390 · The last boot's crash, kept through a power-off: the loader's side (crash-rec-1, K224)

[The entry](journal/390-crash-rec-1.md)

The record cannot be seen in `make run64`: it needs a firmware variables file kept from one boot to the next, and a crash.

| Type | You should see |
|---|---|
| `make crashrec64-test` | `the crash record (x86_64): planted by the loader, handed over and deleted; written by the kernel through SetVariable, handed over and deleted`, then `crashrec64-test passed` |
| `make aarch64-crashrec-test` | `the crash record (AArch64): planted by the loader, handed over in /chosen and deleted`, then `aarch64-crashrec-test passed` |

---

## 391 · A panic's last words, kept by the firmware (crash-words-1)

[The entry](journal/391-crash-words-1.md)

`make crashwords64-test`. Its last line says what it checked: "the panic's last words through the firmware: written by the panic handler, handed over and logged after a power cut; ...".

---

## 392 · Every way the kernel stops leaves its last words in the firmware (crash-words-2, K224)

[The entry](journal/392-crash-words-2.md)

The words cannot be seen in `make run64`: they need a crash and a variables file kept from one boot to the next.

| Type | You should see |
|---|---|
| `make crashstop64-test` | `the last words through the firmware: a CPU exception's and init's end's, written as the kernel halted, handed over at the next boot`, then `crashstop64-test passed` |

---

## 393 · The AArch64 kernel writes its crash record to the firmware too (crash-rec-2, K224)

[The entry](journal/393-crash-rec-2.md)

- `cargo test --lib` (kernel) for `efiruntime`; `make -C bootloader test` (265 checks).
- For the night: `aarch64-crashrec-test` (seven boots: plant, handed over, `crashrec=write`, handed over, nothing; a `fault-null` kernel stops and writes, the next boot is handed it), `crashrec64-test`, `crashstop64-test`, `aarch64-uefi-test`, `aarch64-menu-test`, `aarch64-secureboot-test`, `aarch64-test`, `smp64-test`, `boot64-uefi-test`.
- What to look for on AArch64: `[efi] runtime services at 0x...: N regions, M pages mapped where they are`. A fault kernel says `[crash] these last words (N bytes) are in the firmware's variable TaajCrash`. If it says `was not written: Status(...)`, the firmware refused, and its status is the lead.

---

## 394 · The debugger's kernel side, 1: stable thread ids, a thread list, start stopped, detach (debug-kernel-1)

[The entry](journal/394-debug-kernel-1.md)

- Builds: `make kernel64 kernel-aarch64` (all programs, both CPUs).
- `make unsafe-check`: clean.
- The kernel's host tests: 334 passed, the new `CapTable::any` test among them.
- The ABI's host tests: 62 passed.
- `sh -n` on `debug-test.sh`: the syntax is fine.
- **For the night:** `debug-test` (in `make test64`). Also `boot64-test` and `aarch64-test`: process start and handle close are on every program's path.

---

## 395 · Starting a program stopped through init, and the debugger-ends test (debug-init-stopped)

[The entry](journal/395-debug-init-stopped.md)

- `make user64 user-aarch64`: builds.
- `cargo check` of both kernels: clean.
- The kernel's host tests: 334 passed.
- The ABI's host tests: 63 passed, the new `a_stopped_run_is_still_what_it_starts_and_says_so` among them.
- `sh -n` on `debug-test.sh`: the syntax is fine.
- **For the night:** `debug-test`, and `boot64-test` and `aarch64-test` (init's run path, and every process's end).

---

## 396 · The debugger's kernel side, 2: hardware single-step, breakpoints and watchpoints (debug-kernel-2)

[The entry](journal/396-debug-kernel-2.md)

- Builds: `make kernel64 kernel-aarch64` (all programs, both CPUs).
- `cargo check`: x86 with `gdb-stub` and with `separate-tables`; AArch64.
- `make unsafe-check`: clean.
- The kernel's host tests: 342 passed, `hwdebug`'s 8 among them, including the held-back decision.
- `hwdebug::debug_entry` was disassembled in the built kernel: it lies between `__user_entry_start` and `__user_entry_end`, and calls nothing.
- The ABI's host tests: 63 passed.
- stepee's table was read from both binaries and matches its code.
- **For the night:**
  - `boot64-test`, whose `check-boot.sh` needs the debugger self-test line.
  - `aarch64-test`, which needs the same.
  - `debug-test`.
  - A boot with `separate-tables`, under KVM, for the held-back path on a real CPU. The `[selftest] held back: ...` line should then count at least 2.
  - Under KVM and TCG both, since debug registers are emulated differently.
- **The night's fix (2026-12-11, the Bugs above), booted under the test lock:**
  - before it: stepcheck failed the same way under KVM with 1 and 2 CPUs and under TCG with 2 (exit 160);
  - after it: `[selftest] debugger: entry stop, ...` under KVM with 1, 4 and 20 CPUs and under TCG with 2. `check-boot.sh` passes on each of the four logs with its own CPU count, and nothing panics;
  - the `held back` line said 0 exceptions dropped in all of them. Neither QEMU's TCG nor this host's KVM held the trap back into the entry in a plain boot, so the separate-tables KVM boot above is still the night's.

---

## 397 · Exec that keeps the pid, step 1: the rules, host-tested (j57-1)

[The entry](journal/397-j57-1.md)

- `cargo test --lib --target x86_64-unknown-linux-gnu` in `kernel/kernel64`: 339 pass. Six are new (`exec::tests`):
  - exec, exit and kill by one word;
  - exec against end, 2000 races, exactly one wins;
  - 1000 execs leave 2 records, one hop;
  - no signal lost through 8 execs under 4 senders, 300 rounds; the test fails if either half of the protocol is removed;
  - a waiter never takes an exec for an end;
  - `now` stops at its bound.
- `cargo test` in `kernel/abi`: 62 pass. The kernel's library builds for `x86_64-unknown-none`.
- Boot tests: for the night (nothing in a boot changes).

---

## 398 · Exec that keeps the pid, step 2: the process record on the rules (j57-2)

[The entry](journal/398-j57-2.md)

- `cargo test --lib` in `kernel/kernel64` (host): 341 pass, among them the kill and watcher races of Track A's review (each fails without its fix).
- The kernel checks for x86_64 and AArch64, with no warnings. Empty program stand-ins were used and then removed; a deliberate error proved `process.rs` was compiled for both.
- Boot tests: for the night. All of `make test64`'s process tests: exit, kill, signals and wait pass through the changed code.

---

## 399 · Exec that keeps the pid, step 3: PROCESS_PREPARE (j57-3)

[The entry](journal/399-j57-3.md)

- `cargo test --lib` in `kernel/kernel64` (host): 342 pass, the forged-ticket refusal among them. `cargo test` in `kernel/abi`: 62 pass.
- The kernel checks for x86_64 and AArch64 with no warnings.
- Boot tests: for the night (every spawn and every process end pass through changed code). Call 85 itself is boot-tested from j57-5.

---

## 400 · Exec that keeps the pid, step 4: PROCESS_EXEC (j57-4)

[The entry](journal/400-j57-4.md)

- `cargo test --lib` in `kernel/kernel64` (host): 344 pass, the carried-signal decision and the debugger's hold on an exec among them. `cargo test` in `kernel/abi`: 62 pass. The kernel checks for x86_64 and AArch64. Boot tests: for the night (no program calls 86 before j57-5).

---

## 401 · Exec that keeps the pid, step 5: init, libc and a boot test (j57-5)

[The entry](journal/401-j57-5.md)

- `cargo test` in `kernel/abi`: 64 pass (the exec order: close-on-exec by the swap, a failed exec leaves the caller whole). `cargo test --lib` in `kernel/kernel64`: 347 pass (signals across the exec: a blocked one kept and delivered once, an unblocked one ends or is dropped, never an entry of 0). The kernel checks for x86_64 and AArch64. libc, init and the shell build for both. Boot tests: for the night (boot64's C programs now run cexec).

---

## 402 · Exec that keeps the pid, step 6: init can read an exec's request (j57-6)

[The entry](journal/402-j57-6.md)

- `cargo test` in `kernel/abi`: 65 pass, among them `an_exec_request_decodes_as_what_it_is`, which fails without the fix.
- Boot tests are for the night, as for `j57-5`: `boot64-test` (the C programs, `cexec` among them), `spawn64-test`, `services64-test`, the signals tests and `debug-test`.

---

## 403 · The debugger and exec, joined (debug-kernel-2-j57)

[The entry](journal/403-debug-kernel-2-j57.md)

- **Host tests:**
  - the kernel library's 356 pass, including `exec.rs`'s, which cover `stays_stopped` and `debuggable`;
  - `abi`'s 67 pass (66 before, plus the new one).
- **Builds:** `make kernel64 kernel-aarch64`, which also builds `user` (init, stepee, stepcheck, cexec) and libc, with no warnings beyond `play.rs`'s known one; `make unsafe-check`.
- **For the night:**
  - `debug64-test` and `aarch64-debug-test` (debug-kernel-1 and 2: stepcheck, the slots);
  - J57's exec tests (`cexec`, the shell's `exec`);
  - `boot64-test`, for init's request path.

---

## 404 · Windows that outlive the display, and 32 of them (desktop-3, K204)

[The entry](journal/404-desktop-3.md)

- `cd gui && cargo test`: 134 tests, among them `a_kept_window_reads_back_as_it_was` and `many_windows_share_the_task_bar`.
- `cd servicefile && cargo test`: 11 tests.
- `make gui64-test` (and `make aarch64-gui-test`) ends with a counter opened, `display crash`, and Alt+Tab and `+` into the kept window. Look for:
  - `[display] asked to crash: ending, for init to start it again`
  - `[init] display ended with code 1 - restarting it`
  - `[display] window 6 "counter" kept across the restart: 240x110 at (328, 278)`
  - `[term] the display was replaced`
  - then `[counter] high contrast off` and `[counter] key +`.
- The windows' picture is now `build/gui64.log.end.ppm`, taken before the crash.
- By hand: `make run64`, `counter &`, Alt+Tab back to the terminal, `display crash`. counter's window comes back where it was, and its count goes on.

---

## 405 · What the GPU is sent: only what changed, in one go (gpu-2, K229's first step)

[The entry](journal/405-gpu-2.md)

- `cd virtio && cargo test`: 30, among them `a_batch_joins_rectangles_that_mostly_overlap`, among them `a_batch_keeps_far_apart_changes_apart`, `a_batch_drops_what_is_covered_and_ignores_the_empty`, `a_full_batch_joins_the_cheapest_pair`; the commands' layout test checks an unfenced flush.
- `cd gui && cargo test`: `damage_beyond_four_rectangles_joins_the_cheapest_pair` (was `..._becomes_one_that_holds_them`).
- `make deskbench64-test`: a third boot, a virtio GPU's screen, `display bench`. Look for `[gpu] bench part 1:`, `part 2:`, `part 3:` and `[display] two corners changed each frame: 100 frames`. The test checks they were printed and that no flush failed - not how fast.
- `make screen64-test`'s virtio GPU boot (K123) draws and flushes through the new path.
- Boots, on the whole stack (gpu-2, desktop-4, desktop-5), under the lock, KVM, on MaK-WSL, 2026-12-09: `deskbench64-test`, `gui64-test`, `screen64-test`, `edit64-test`, `boot64-test`, `aarch64-gui-test`, `aarch64-test` passed (with desktop-4 and desktop-5 on top; the ones `touched-parts.py` picks for virtio, gui and the display).

---

## 406 · A light theme, snapping, virtual desktops (desktop-4, K231 and K233's first steps)

[The entry](journal/406-desktop-4.md)

- `cd gui && cargo test` (140): `every_theme_s_text_is_readable`, `high_contrast_wins_over_light_and_dark`, `a_window_let_go_at_an_edge_snaps_there`, `a_window_let_go_in_the_panel_is_maximised`, `virtual_desktops_show_only_their_own_windows`, `desks_are_switched_and_windows_carried_there`, and the protocol's round trips with `Light`, `Desk`, `CarryToDesk`, `SendToDesk`.
- `make idl-check`.
- Boots, on the whole stack (gpu-2, desktop-4, desktop-5), under the lock, KVM, on MaK-WSL, 2026-12-09: `deskbench64-test`, `gui64-test`, `screen64-test`, `edit64-test`, `boot64-test`, `aarch64-gui-test`, `aarch64-test` passed (the ones `touched-parts.py` picks for the display, gui and the wm protocol).

---

## 407 · German and French keyboards, dead keys; a media player; the browser's design; two screens measured (desktop-5, K234, K236, K235, K232)

[The entry](journal/407-desktop-5.md)

- `make audio64-test`: last, `player tone.wav &` - the log's `[player] tone.wav: 250 ms at 22050 Hz, 1 channel(s)`, `playing from 0 ms`, `played to the end, 250 ms`; the driver's sixth stream (44096 bytes); a fifth tone in QEMU's recording, 735 Hz for 250 ms.
- `cd input && cargo test` (83): `every_layout_s_tables_cover_every_key`, `german_is_qwertz_with_umlauts_altgr_and_dead_keys`, `french_is_azerty_with_its_digits_on_shift`, `marks_compose_with_the_letters_they_go_on`, and the US and Dvorak tests unchanged.
- Boots, on the whole stack (gpu-2, desktop-4, desktop-5), under the lock, KVM, on MaK-WSL, 2026-12-09: `deskbench64-test`, `gui64-test`, `screen64-test`, `edit64-test`, `boot64-test`, `aarch64-gui-test`, `aarch64-test` passed (the ones `touched-parts.py` picks for the display, gui and the wm protocol). `audio64-test` passed after bugs 1 and 2: the player's lines (`[player] tone.wav: played to the end, 250 ms`), the driver's six streams, the five tones.

---

## 408 · Two monitors on one GPU, a scale each; the screens' memory in pieces (desktop-6, K232)

[The entry](journal/408-desktop-6.md)

- Host: `cd gui && cargo test` (145: `screen::` 4 new, `a_window_left_outside_a_smaller_desktop_comes_back_to_its_edge`), `cd virtio && cargo test` (32: `side_by_side`, `attach_backing_pieces`).
- `make idl-check`: `display 1 Monitors 23 count:u8` appended to `idl/abi.lock`.
  - It was 22 at first. `PANE` (Track B's term-3) had taken 22 and announced it in the mailbox; the clash was found on 2026-12-10, before either branch was merged.
  - MONITORS is now 23 in `abi::display`, `idl/display.idl`, the lock, and the generated Rust, C and page. It was the highest number free on every branch of both machines, and is announced in the mailbox.
- Boots under the lock, KVM, MaK-WSL, 2026-12-09 (the ones `touched-parts.py` picks, and the desktop's): `screen64-test` - the GPU boot at 1280x800 in pieces, and the new two-monitor boot (both outputs' pictures, the click on the second, the bench); `deskbench64-test`, `gui64-test`, `boot64-test`, `aarch64-screen-test`, `aarch64-test` passed.

---

## 409 · Input methods: Chinese typed as pinyin, through a window of its own (ime-1, K234)

[The entry](journal/409-ime-1.md)

- Host: `cd input && cargo test` (91, `ime::` 8: nihao, paging, digits, Backspace, Escape, Enter, a partial candidate), `cd gui && cargo test` (145: the protocol's new requests and event round trip; an empty Commit and a short Caret refused).
- `cd protocols && cargo test` (41: the three new requests' bytes the same from the IDL and from `gui::protocol`).
- `make idl-check`: `window 1 InputMethod 9`, `Commit 10 text:bytes`, `Caret 11 x:u16 y:u16 height:u16`, `InputMethodOn reply kind:u8 on:u8` appended to `idl/abi.lock`.
- Boot, under the lock, KVM, MaK-WSL, 2026-12-09: `gui64-test`'s new boot - `ime pinyin &`, "echo " typed, Ctrl+Space, "nihao", space, Ctrl+Space, Enter: `[ime] committed "你好"`, `[display] the input method typed "你好" into window 1`, `[shell] line: "echo 你好"`. `screen64-test`, `aarch64-gui-test`, `kernel64-test` passed on the whole stack.

---

## 410 · A software rasteriser with OpenGL ES 2's model, and the paths to a GPU (gl-1, K230)

[The entry](journal/410-gl-1.md)

- Host: `cd gl && cargo test --release` (12): four reference images (`gl/tests/reference/{triangle,depth,perspective,cube}.ppm`, looked at before committing), shared edges drawn once, the nearer wins whichever is drawn first, alpha blending, near-plane clipping and a triangle behind the eye, culling and strips' winding, indices and one past the end, NaN and far-off coordinates, the scissor, the arithmetic. Added to `kernel64-test`.
- Boot, under the lock, KVM, MaK-WSL, 2026-12-09: `gui64-test` runs `gldemo 120`: `[gldemo] 120 frames, 320x240: 15538 us a frame drawn, 49 frames a second shown; 720 triangles, 440 culled, 974234 pixels written`. `aarch64-gui-test` and `kernel64-test` passed on the whole stack.

---

## 411 · HTML read and laid out: `browse`, a reader of local pages (browse-1, K235)

[The entry](journal/411-browse-1.md)

- Host: `cd html && cargo test` (11): the tokenizer on attributes and references, raw text, broken input never a panic, the implied end tags, end tags closing what is inside, the site's front page (its links, its heading, its five bullets, its `pre`), narrower is taller, the about page's table rows, collapsing margins, resolving links inside the site. Added to `kernel64-test`.
- Boot, under the lock, KVM, MaK-WSL, 2026-12-09: `gui64-test`'s disk has the site (`put-site`); `browse www` (the directory's index.html), Tab and Enter on the https link (`is off this machine`), Tab and Enter on `/about/` (`following /about/ to /www/about/index.html`, the about page laid out), Backspace (`back to /www/index.html`). `aarch64-gui-test` and `kernel64-test` passed on the whole stack.

---

## 412 · desktop-7: the lost "/" and "." found (a test's), a GPU's screens' memory sized by its outputs, and a clock and a calendar (K232, K236)

[The entry](journal/412-desktop-7.md)

- Host: `cd gui && cargo test` (`gui::clock`: five tests, among them days to dates and back over 800 000 days either side of 1970, February 2026's grid, and a timer done only once).
- Boots, under the lock (KVM), the six `tools/touched-parts.py` names:
  - First run: `screen64-test` (4000 KiB for one output, 20160 KiB for two), `aarch64-gui-test`, `aarch64-screen-test` and `boot64-test` passed. `gui64-test` failed (bug 3), and `aarch64-test` failed (bug 4, not this branch's).
  - After the fix: `gui64-test` passes, with `[shell] line: "browse /www/index.html"`, the calendar's February and March 2026, the clock's timer done and its stopwatch started and stopped. `aarch64-test` passes.

---

## 413 · desktop-8: a display controller's screens' budget given back when freed, and a GPU driver started again on the same screen (K232)

[The entry](journal/413-desktop-8.md)

- Boots (KVM, under the lock): `screen64-test`, `aarch64-screen-test`, `boot64-test`, `aarch64-test` (`tools/touched-parts.py`).

---

## 414 · A stable toolkit, its lock, and a guide for app makers (toolkit-1)

[The entry](journal/414-toolkit-1.md)

- `cargo test --test toolkit_api` in `gui/`: the toolkit's stable interface held to `gui/toolkit.lock`. After a deliberate change: raise `gui::toolkit::VERSION`, then `TOOLKIT_LOCK=write cargo test --test toolkit_api`.
- On TheTaaJ: `greet &`, type a name, Enter.
- `docs/app-guide.md` is the guide.### 3. The test disks had no room for greet with term-3 and shell-6

- **Evidence.** gui64-test and edit64-test, run on one merge of term-3, shell-6 and toolkit-1: `FAIL: disk-room: build/gui64.log.disk has 141 blocks free of 3072 (564 KiB) after its files; its tests need 192 at least (TEST_DISK_MIN_FREE)`.
- **Cause.** greet is 461 KB (113 blocks): every program that draws text carries the toolkit, the shaper and Unicode's tables. It was in `DISK_PROGRAMS`, so it went on every test disk, and the terminal and the shell grew on the other two branches. Without greet the merge had 254 blocks free.
- **Fix.** I first made every test disk 14 MiB. I took that back for the fix that already exists, on desktop-5 (Track F): an application goes in `APP_PROGRAMS`, onto the run disks and only onto the disks of the tests that use it. This branch is therefore a **detached merge with `origin/desktop-5`**, and TheKernel's toolkit-1 is merged with desktop-5's kernel (a42d973).
  - `APP_PROGRAMS += greet`;
  - edit64-test's and aarch64-edit-test's disks get greet, at 16 MiB (`BOOT_TEST_DISK_BLOCKS`), as desktop-5 did for audio64-test's player.

  **The merge night must take desktop-5 (and so desktop-3 and desktop-4 under it) before toolkit-1.** (The other existing fix, sysinfo-1's 16 MiB test disks, would have put greet on every disk.)
- **Proof.** edit64-test and aarch64-edit-test on the merge: see How I checked it.

## How I checked it

- **`cargo test --test toolkit_api` in `gui/`**: 4 tests - the interface matches its lock; it is read whole (a free function, a method, a field, a variant with fields, an enum of `gui::text`, and what is left out); each kind of change needs its version; braces in strings and characters do not count.
- **The check fails when it should**: a parameter added to `Form::set_focus` by hand made it fail ("taken away or changed - the major version must go up (now 1.0): widgets: Form::pub fn set_focus(&mut self, index: usize)"), and it passed again when taken out.
- **`cargo test` in `gui/`**: every other test still passes.
- **edit64-test**, under the lock, on this branch's commits put on top of shell-6: greet opened, greeted Ada, closed.

## Not done

- **GTK or Qt** on the display (K275's last part; after K216 and K230).
- **A C interface** to the toolkit.
- **An application's own menu entry** from its manifest.
- **`Theme` stable**: when the themes are done.

## For the coordinator

Item rows (on `spawn-1`) to get "Built on branch toolkit-1": **K275** (its first step: version, stability, the check, the guide, the example).

## Testing note

- `cargo test --test toolkit_api` in `gui/`: the toolkit's stable interface held to `gui/toolkit.lock`. After a deliberate change: raise `gui::toolkit::VERSION`, then `TOOLKIT_LOCK=write cargo test --test toolkit_api`.
- On TheTaaJ: `greet &`, type a name, Enter.
- `docs/app-guide.md` is the guide.

---

## 415 · desktop-9: the toolkit's gaps filled - a grid, a large label, attention and notices, a timed wait (toolkit 1.2); clock and calendar on them (K236, K275)

[The entry](journal/415-desktop-9.md)

- Host: `cd gui && cargo test` (151 + the API lock's 4; the grid's test among them).
- Boots: see Testing notes.

---

## 416 · browse-2: a CSS subset, pictures and forward for TheTaaJ's own reader (K235)

[The entry](journal/416-browse-2.md)

- Host: `cd html && cargo test` (samples 11, css 8).
- Boots: see Testing notes.

---

## 417 · ime-2: a second input method - Devanagari by transliteration, its words shaped as HarfBuzz shapes them (K234)

[The entry](journal/417-ime-2.md)

- Host: `cd input && cargo test` (93), `cd ttf && cargo test --test ime_words`.
- Boots: see Testing notes.

---

## 418 · browse-3: pages from the web, and forms, for TheTaaJ's own reader (K235)

[The entry](journal/418-browse-3.md)

- Host:
  - `cd html && cargo test`: samples 11, css 8, forms 1, url 3;
  - `cd net && cargo test --test http_client`: 8.
- Boots, under the lock (`flock /tmp/taaj-test64.lock`):
  - `browse64-test` (new);
  - `gui64-test` (the link to the web);
  - `boot64-test` and `aarch64-test` (always, `tools/touched-parts.py`).
  - Results: `browse64-test` passed after bug 1's fix, its HTTPS steps included; `gui64-test` passed. `boot64-test` and `aarch64-test` passed on text-1's top, which has this branch under it.

---

## 419 · text-1: small TrueType text drawn better (K231)

[The entry](journal/419-text-1.md)

- Host:
  - `cd ttf && cargo test`: 16 in the library; `ime_words` 1; `text_quality` 5.
  - `cd gfx && cargo test`: 17, the sRGB tables and the blending among them.
  - `cd gui && cargo test`: 151, and toolkit_api 4: the toolkit's lock is unchanged.
- Boots, under the lock, on this branch's top (with browse-3 under it):
  - pass: `screen64-test`, `gui64-test`, `edit64-test`, `aarch64-gui-test`, `aarch64-test`;
  - `boot64-test`: once failed, then passed (bug 4).

---

## 420 · Programs and GL ES 2's API for the software rasteriser (gl-2, K230)

[The entry](journal/420-gl-2.md)

- Host: `cd gl && cargo test` (20, debug): gl-1's 12 (the perspective reference rewritten, bug 4) and 8 new - the API's triangle equal to gl-1's reference drawn by the fixed shader, the depth test in either order and off, six blend pairs, robust reads and `glGetError`, the viewport and scissor from the bottom, the depth mask on draws and clears, the scene's two references (`gl/tests/reference/scene-{0,70}.ppm`, looked at before committing) with discards and culls counted, and the glass. `inverse_sqrt` against the host's 1/sqrt in the arithmetic test.
- Boot, under the lock, KVM, MaK-WSL, 2026-12-10, on gl-2 (TheTaaJ `0d23c4f3`, TheKernel `09d8c80`): `gui64-test` passed twice (gldemo's cube and scene, the lines in Measured), `kernel64-test` passed (gl's 20 host tests in debug among them), `aarch64-gui-test` passed on its second run. Its first run failed at "counter was told Enter came up, but its down went to the terminal (K116)" - a focus check in counter's part of the test, before any gl program (gldemo is not run on AArch64); passed when run again, nothing changed.

---

## 421 · Hard float for every program (hardfloat-1)

[The entry](journal/421-hardfloat-1.md)

- **Host:**
  - `make user64 libc64 cprogs64 user-aarch64 cprogs-aarch64 iso64 kernel-aarch64 unsafe-check kernel64-test` in this tree: all passed; kernel64-test 1670 tests in 91 suites, none failed.
  - `cxx64` and `cxx-aarch64` were not run here: they need LLVM 23 for the host (`make host-llvm`, an hour or two), which this tree does not have. The night's build has it. The C++ programs are linked again at every `cxx64` run.
  - **No old link left:** every program in `build/c` (28) and `build/c-aarch64` (26) is newer than its new `libc.a`.
  - `cargo test` in `gl` and `ttf`: all passed.
  - `rustc --print target-spec-json` diffed against the new spec: only the float lines differ.
- **Boot, step 1 (day):** `smp64-test` and `aarch64-test` passed on the real kernel; both scratch kernels failed as in the table.
- **Boot, step 2 (day):** the first hard-float build (`f0d630f3`) passed `gui64-test` and `aarch64-test`.
- **For the night:**
  - the full sweep: `make test64` (every x86_64 and AArch64 boot test), since every program changed;
  - the after half of the measurements: `gui64-test` for the text line, `ipcbench64-test`, five timed boots to the shell.

---

## 422 · Chapter 15's code quotes brought back to the code (docs-ch15-quotes)

[The entry](journal/422-docs-ch15-quotes.md)

Documentation only: no code, no build or boot test changes. The quotes were checked by reading each against its file at this branch.

---

## 423 · RISC-V 64: the third architecture, as far as threads (arch-riscv64)

[The entry](journal/423-arch-riscv64.md)

- `make kernel-riscv64`: builds `build/riscv64/Image` (on every machine).
- `make riscv64-test`: "riscv64-test: plain passed", "sbi-timer passed", "smp2 passed", the five "fault-... passed", then "riscv64-test: all passed". Without `qemu-system-riscv64`: "the RISC-V kernel was built, its boots are not run".
- By hand: `qemu-system-riscv64 -M virt -m 512M -nographic -kernel build/riscv64/Image` - the lines above, and QEMU ends by itself.

---

## 424 · RISC-V 64: the other harts (arch-riscv64-2)

[The entry](journal/424-arch-riscv64-2.md)

Run tonight (development only, no boots):

- `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu riscv64`: 11 passed (the 7 new `riscv64::harts` tests and the 4 of `riscv64`); the whole library: 345 passed.
- `make kernel-riscv64`: builds, no warnings. The disassembly of `secondary_start` checked by hand: `boot_root`'s address by `auipc`, the Sv48 mode bits, the jump through the literal, `START`'s fields at 0, 8, 16.
- `tools/unsafe-check.sh`'s lints on the RISC-V kernel (`cargo clippy --target riscv64imac-unknown-none-elf`, `undocumented_unsafe_blocks` and `missing_safety_doc` as errors): clean.
- `cargo check --release` for `aarch64-unknown-none-softfloat` and `x86_64-unknown-none` (tlb.rs's cases were split): clean.

For the night test, the boots (`make riscv64-test`, under the test lock):

- `riscv64-test: plain passed`, `sbi-timer passed` - one hart, as before ("1 hart: no others to start").
- `riscv64-test: smp2 passed` - "[smp] 2 harts awake: CPU 1 (hart N) started by the firmware (the SBI's HSM)", "[smp] counting together: 2 harts reached 200000 of 200000 with a lock", "[smp] 2 harts run threads".
- `riscv64-test: smp4 passed` - the same with 4 (400000).
- the five `fault-... passed`, then `riscv64-test: all passed`.

---

## 425 · RISC-V 64: a stack for running out, per hart (arch-riscv64-3)

[The entry](journal/425-arch-riscv64-3.md)

- `make kernel-riscv64`: builds, no warnings. The disassembly of the overflow path checked: `tp` compared with 256, the table's entry loaded, and the image's stack used when it is 0.
- The unsafe lints (`cargo clippy --target riscv64imac-unknown-none-elf`, as `tools/unsafe-check.sh`): clean.
- For the night test: `make riscv64-test`'s `fault-stack` (the boot hart overflows: "kernel stack overflow", the image's stack as before), and `smp2` and `smp4` (every hart started with its two stacks).

---

## 426 · RISC-V 64: user mode, the kernel's half (arch-riscv64-4)

[The entry](journal/426-arch-riscv64-4.md)

Run tonight (no boots):

- `make kernel-riscv64`: builds, no warnings. The entry's disassembly checked: the swap and its branch, the two save paths meeting at `.Lsaved`, SPP tested on the way back, `sstatus` written before `sscratch` on the way to a program.
- The unsafe lints on the RISC-V kernel (`cargo clippy --target riscv64imac-unknown-none-elf`, as `tools/unsafe-check.sh`): clean.
- `cargo check --release` for AArch64 and x86_64: clean (threads.rs's new `pointer` is compiled for RISC-V only, so the others have no unused function).
- `cargo test --lib --target x86_64-unknown-linux-gnu`: all pass, `riscv64::tests::causes` now checking the signals; abi's tests pass.

For the night test: `make riscv64-test` must still pass all its boots (this step changes the entry every trap goes through, the kernel's included: the breakpoint and interrupt round-trips of every boot check it). No boot runs a program yet.

---

## 427 · RISC-V 64: a program's floating-point registers, and the idle loop's halt (arch-riscv64-5)

[The entry](journal/427-arch-riscv64-5.md)

- `cargo test --lib --target x86_64-unknown-linux-gnu`: 347 passed, `riscv64::fp`'s 2 among them.
- `make kernel-riscv64`: builds, no warnings; `fp_save`/`fp_zero` disassembled. The unsafe lints on the RISC-V kernel: clean. `cargo check --release` for AArch64 and x86_64 (threads.rs's new field, the empty `fp_leave`/`fp_enter`): clean.
- For the night: `make riscv64-test`, all boots. Every boot runs kernel threads through `fp_leave`/`fp_enter` with FS Off. No program uses FP until `user/` and libc are built for riscv64 (lp64d).

---

## 428 · RISC-V 64: the programs and the C library built for it (user-riscv64-1)

[The entry](journal/428-user-riscv64-1.md)

All built with this machine's LLVM 18.1.3, as on the other laptops.

- **RISC-V builds:**
  - `make user-riscv64`: all 118 programs, with `crypto/build.rs`'s RISC-V arm (committed after TheJat-WSL's yes).
  - `make cprogs-riscv64`: libc.a and the C programs; ELF flags "RVC, double-float ABI"; `regs`'s `_start` disassembled.
  - `make kernel-riscv64`: builds.
- **The other CPUs, nothing broken:** `make user-aarch64`, `cprogs-aarch64` and `libc64` build; `cargo check` for the PC's programs passes.
- **Lints and host tests:**
  - `make unsafe-check`: clean, now with libc for RISC-V.
  - `make libc-test`: passes.
  - The kernel's host tests: 347 passed.
  - `abi`'s tests: passed (`BREAKPOINT_RISCV64`).
- `make crypto-ct-test` on x86-64, with the arm, on this branch: passed ("every branch is one that was read").
- **For the night, after the merge:** `make crypto-ct-test` on x86-64 again, TheJat-WSL's check that the RISC-V arm in `crypto/build.rs` changes nothing for the PC. Also `make riscv64-test` (the FP selftest now runs on RISC-V), and `aarch64-test` and `test64` as for any change to libc's shared files.

---

## 429 · RISC-V 64: the first programs, built into the kernel (user-riscv64-2)

[The entry](journal/429-user-riscv64-2.md)

- `make kernel-riscv64`: builds the seven programs, `ctls` and the kernel, with `crypto/build.rs` as on `main`, untouched. `ctls`'s TLS segment: at 0x430ae0 (32 past a multiple of 64), aligned on 0x40; lld's warning seen by hand. The two new target directories were made, each with its `cc.stamp`.
- The kernel's host tests: 348 passed, including the two loader tests above.
- `make unsafe-check`: clean.
- `cargo check` of the AArch64 and x86_64 kernels: clean.
- `make cprogs64 C_PROGRAMS=ctls`: `ctls` builds for the PC.
- **For the night:** `make riscv64-test`. Every boot must now say `[selftest] user: hello exited 42, spin, heapcheck, regs and ctls exited 0, peek, cli and memro were killed; 16 processes, nothing leaked`, then the ASLR line.

---

## 430 · RISC-V 64: the virtio devices, and a disk driven from user mode (rv-devices-1)

[The entry](journal/430-rv-devices-1.md)

- `make kernel-riscv64`: builds, with the 14 built-in programs and `ctls`; again after the merge of `user-riscv64-1`'s crypto arm and with the `CC` script gone.
- The kernel's host tests: 348 passed.
- `make unsafe-check`: clean.
- `cargo check` of the AArch64 and x86_64 kernels: clean. Their code is unchanged; the `Mmio` cfgs now say "AArch64 or RISC-V".
- `sh -n scripts/riscv64-test.sh`: the syntax is fine.
- **For the night:** `make riscv64-test`, now five boots and the fault kernels. Also `aarch64-test`, since `device.rs` and `mmio_devices.rs`'s cfgs changed, though their code did not.

---

## 431 · RISC-V 64: init, the serial terminal and the shell (rv-devices-2)

[The entry](journal/431-rv-devices-2.md)

- `make kernel-riscv64`: builds all 118 programs for RISC-V, `ctls` and the kernel (image 4.6 MiB, inside the boot tables' 32 MiB).
- `serial` builds for RISC-V and AArch64.
- The kernel's host tests: 348 passed.
- `make unsafe-check`: clean.
- `cargo check` of the AArch64 and x86_64 kernels: clean.
- `sh -n` on `riscv64-test.sh`: the syntax is fine.
- **For the night:** `make riscv64-test`, six boots and the fault kernels. Also `aarch64-test` (`serial.rs` and `start_init` are shared with it).

---

## 432 · RISC-V 64, a screen, input and power (rv-screen-1)

[The entry](journal/432-rv-screen-1.md)

- **Builds:** `make kernel64 kernel-aarch64 kernel-riscv64` on top of `rv-devices-2-debug`.
- **For the night:** `riscv64-test`, which now boots the screen too; `aarch64-test` and `screen-test` on AArch64, since `power.rs` changed.

---

## 433 · RISC-V 64, a disk of its own programs (rv-disk-1)

[The entry](journal/433-rv-disk-1.md)

- `make riscv64-disk` made the image without error:
  - 92 programs in `bin/` (the disk programs, apps and C programs), each a RISC-V ELF (`file`: "UCB RISC-V, RVC, double");
  - 11 fonts in `/fonts`;
  - 28373 blocks free;
  - `tfstool fsck` clean.
- **For the night, once merged:** `make riscv64-disk-test`, which needs `qemu-system-riscv64`.

---

## 434 · RISC-V 64, the AIA: device messages for PCI (rv-aia-1)

[The entry](journal/434-rv-aia-1.md)

- **Host tests:** all 361 of the kernel's pass, among them 6 for RISC-V's tree and the AIA's numbers.
- **Builds:** `make kernel64 kernel-aarch64 kernel-riscv64`; `make unsafe-check`.
- **For the night, once merged:**
  - `riscv64-test` (the PLIC's way, unchanged);
  - `make riscv64-pci-test` (the AIA, NVMe and the network card on PCI).

---

## 435 · The IOMMU everywhere: AMD-Vi, ARM's SMMUv3, several VT-d units, and the disk drivers on clients' memory (iommu-2: K221, K80's rest)

[The entry](journal/435-iommu-2.md)

`iommu64-amd-test`: two q35 machines at once with `-device amd-iommu,dma-remap=on`, the disk on ahci and on blk, edu on each; `iommu-test.sh`'s checks with IOMMU=amd and DISK_ON. `aarch64-smmu-test`: aarch64-pci-test.sh's four machines on `virt,iommu=smmuv3`; any refusal fails the test. The `dma-remap=on` is needed by QEMU 10; QEMU 8 translated without it.

---

## 436 · VT-d's scopes followed through bridges: the graphics unit, RMRRs behind root ports (iommu-3: K27/K221's rest for Intel GPUs)

[The entry](journal/436-iommu-3.md)

`make kernel64-test` runs the `vtd` tests; `iommu64-test` and `iommu64-amd-test` boot with QEMU's IOMMUs.

---

## 437 · iommu-4: what only the superseded branches had - edu on AArch64, the GICv2m line, AHCI's PRD limits (K27, K80)

[The entry](journal/437-iommu-4.md)

Copied from this entry's "How I checked it" and "Boot tests: for the night", so that `docs/testing-notes.md` has it. The day's rule: develop only, tests at night - no boot of this branch has run.

Host tests and builds, done:

- `cargo test` in `ahci`: 28 passed (1 new: one PRD entry's limits).
- `cargo test --lib` in `kernel/kernel64`: 350 passed.
- `cargo check --release` of edu and ahci (AArch64), ahci (x86_64), and the kernel for both: clean.
- `bash -n` on `aarch64-pci-test.sh`.

For the night, on this branch as pushed:

1. `make aarch64-smmu-test`: edu's lines and its one refusal on the AHCI machine; the v2m line.
2. `make aarch64-pci-test` and the `GIC=3` and noncoherent runs: unchanged.
3. `make iommu64-test`, `iommu64-amd-test`: unchanged.
4. `make aarch64-test`: unchanged.

---

## 438 · RISC-V 64, the IOMMU: each PCI device's DMA and messages confined (rv-iommu-1)

[The entry](journal/438-rv-iommu-1.md)

- **Host tests:** all 392 of the kernel's pass (378 after the merge with `iommu-4`; 14 new).
- **Builds:** `make kernel64 kernel-aarch64 kernel-riscv64`, no new warnings; `make unsafe-check`.
- **For the night, once merged:**
  - `riscv64-test`, and `make riscv64-pci-test` (no IOMMU: unchanged);
  - `IOMMU=1 make riscv64-pci-test` (the IOMMU, NVMe and the network card translated, no refusal);
  - Track E's IOMMU boots, since `iotables`' walk changed for all three formats (in form only): `iommu64-test` (VT-d - there is no `iommu64-vtd-test` target; this is it), `iommu64-amd-test` (AMD-Vi) and `aarch64-smmu-test` (SMMUv3).

---

## 439 · RISC-V 64, the IOMMU as a PCI function (rv-iommu-2)

[The entry](journal/439-rv-iommu-2.md)

- **Host tests:** all 397 of the kernel's pass (392 before; 1 in `devicetree`, 1 in `riscviommu`, 3 in `pci`).
- **Builds:** `make kernel64 kernel-aarch64 kernel-riscv64`, with no new warnings once the dead-code one was fixed; `make unsafe-check`.
- **For the night, once merged:**
  - `IOMMU=pci make riscv64-pci-test` (new);
  - `IOMMU=1 make riscv64-pci-test` and `make riscv64-pci-test` (unchanged in what they check);
  - Track E's IOMMU boots (`iommu64-test`, `iommu64-amd-test`, `aarch64-smmu-test`): `settle` and `enable` now open the gate, which binds nowhere there, and BUS_MASTER asks it first.

---

## 440 · RISC-V 64, address-space tags (rv-asid-1)

[The entry](journal/440-rv-asid-1.md)

- **Host tests:** all 402 of the kernel's pass (397 before; 5 in `riscv64::asid`, the fifth for the RFENCE decision).
- **Builds:** `make kernel64 kernel-aarch64 kernel-riscv64`, with no new warnings; `make unsafe-check`.
- **For the night, once merged:**
  - `make riscv64-test`, every boot (`plain`, `sbi-timer`, `smp2`, `smp4`, `disk`, ...), now also checking the ASID line and the kept switches;
  - `make riscv64-disk-test` and `make riscv64-pci-test` (the shell and programs on several harts);
  - nothing changes for x86_64 or AArch64 apart from `Space::tag`, which is unused there.

---

## 441 · RISC-V 64, a page given to a program fences one hart (rv-fill-fence-1)

[The entry](journal/441-rv-fill-fence-1.md)

- **Host tests:** all 406 of the kernel's pass (402 before; 4 in `riscv64::spurious`).
- **Builds:** `make kernel64 kernel-aarch64 kernel-riscv64`, with no new warnings; `make unsafe-check`.
- **For the night, once merged:**
  - `make riscv64-test`, `make riscv64-disk-test` and `make riscv64-pci-test` (programs on several harts, faulting in pages);
  - on x86_64 and AArch64, the usual test64 (the hook is `commit_mappings` there).

---

## 442 · LoongArch64, the first step: exceptions, the TLB refill, the timer, threads (arch-loongarch64)

[The entry](journal/442-arch-loongarch64.md)

- **Host tests:** all 402 of the kernel's pass (392 before; 8 in `kernel64::loongarch64`, 2 in `paging`).
- **Builds:**
  - `make kernel64 kernel-aarch64 kernel-riscv64`: unchanged, no new warnings.
  - `make kernel-loongarch64`, and the five fault kernels (`--features fault-page` etc.): no warnings.
  - `make unsafe-check`.
- **Read from the build, not run:**
  - The ELF's entry is 0x200000.
  - Its segments' physical addresses are 0x200000 on.
  - `_start` is its first instruction, and assembles as written (checked with `llvm-objdump`).
- **For the night (opt-in, not `test64`):**
  - `make loongarch64-test`, with Risks 1-14 checked against its log, `build/loongarch64/plain.log`.
  - `riscv64-test`, since the RISC-V cases in `tlb.rs`, `power.rs`, `ipc.rs` and `symbols.rs` were widened (unchanged for RISC-V).

---

## 443 · The boot lane and Era 28's ports, joined for the night (boot-arch-join)

[The entry](journal/443-boot-arch-join.md)

- **Host tests:** the kernel library's 453 pass; `abi`'s 69 pass.
- **`cargo check --release`** of the kernel for x86-64, AArch64, RISC-V and LoongArch: no errors, no warnings.
- **Builds:** `make kernel64 kernel-aarch64 kernel-riscv64 kernel-loongarch64`, which builds `user`, `libc` and the C programs for each, with only `play.rs`'s known warning; `make unsafe-check`.
- **For the night:** boot-arch.md's tests per line, all of them, on this one merge. Then `riscv64-test` and `loongarch64-test` on the merged whole, for the fixes above.

---

## 444 · K45's job control on RISC-V and LoongArch: checked, and the RISC-V test ready (boot-arch-join)

[The entry](journal/444-k45-rv.md)

- **Host tests and checks:** as above, on the trial merge.
- **For the night**, once K45 is merged: `make riscv64-disk-test` with the patch applied.

---

## 445 · K?-blk-stall's close-out: not seen since entry 314 - every stop of `blk` came after the machine stood still

[The entry](journal/445-blk-stall-2.md)

Nothing to boot: `tools/stall-scan.py` reads logs only. To use it after a night test: `tools/stall-scan.py --since YYYYMMDD` (default service `blk`; `--service fs` for another). A stop whose "longest gap before" is a second or more is the machine standing still, not the service; see whether other logs were silent then.

boot tests: none (analysis only).

---

## 446 · K?-oom-stall: one `mmap(PROT_NONE)` of 64 GiB walked 16M pages with interrupts off

[The entry](journal/446-oom-stall-1.md)

`tools/stall-scan.py --since YYYYMMDD` after the night test. A long gap during the memory tests on this branch is a regression of this fix. The host measurement: the command above.

---

## 447 · K?-long-unmap: `munmap` gives up its locks between chunks, its addresses held back meanwhile

[The entry](journal/447-long-unmap-1.md)

Boot tests (when tests run again):
- `bigmem64-test` and `aarch64-bigmem-test` (a large touched `munmap`);
- `pages64-test` and `aarch64-pages-test` (big pages unmapped whole);
- `fault64-test` (a touch of unmapped memory);
- `protect64-test`;
- `aarch64-conformance-test` and `conformance64-test`.

A program touching memory it is unmapping on another thread now faults at once - as on Linux, where the order is not promised.

---

## 448 · K?-long-unmap, the rest: `mprotect` and `MADV_DONTNEED` walk in chunks, the part walked marked

[The entry](journal/448-long-unmap-2.md)

Boot tests (when tests run again):
- `protect64-test` (and its AArch64 half) - `mprotect`;
- `bigmem64-test` and `aarch64-bigmem-test`;
- `pages64-test` and `aarch64-pages-test`;
- `fault64-test`;
- `conformance64-test` and `aarch64-conformance-test` (libc-test's `mprotect` and `madvise` tests).

---

## 449 · The shell before the network (boot-6, K259 steps 3-4)

[The entry](journal/449-boot-6.md)

- `servicefile`'s `init_conf_keeps_its_order_promises` reads the real `init.conf`. It fails if the shell is moved after the network, if the registry, fs, logd, swapd or settingsd are moved after the shell, or if `power` is not last.
- For the night: `make boot-timeline` on `main` and on this branch (the median of `[shell] ready` after `[kernel] boot done`), `boot64-test`, `boot64-uefi-test`, `smp64-test`, `power64-test`, `net64-test`, `handles64-test`.
- Order changes in `init.conf` also change the stop order (K149, the reverse). Check what stops before what, not only what starts first.

---

## 450 · The BIOS loader moves the kernel too (boot-7, K135's BIOS half)

[The entry](journal/450-boot-7.md)

- `stage2-test` (host): `moves_a_kernel_whose_place_is_taken` and `the_window_follows_a_moved_kernel` cover the BIOS loader's move (K135). No QEMU boot can move it: SeaBIOS keeps nothing at 1 MiB.
- For the night: `boot64-test`, `smp64-test`, `big64-test`, `la57-64-test`, `install64-test`, `ab64-test`, `uefi-place64-test`. They show the kernel is still put where it is linked when nothing is in the way.
- Lesson: a host test that reuses one buffer across many tests can find it sitting on an address that is now in use. `elf_test.c`'s file buffer was the 32-bit staging buffer after the 32-bit tests (Bug 1).

---

## 451 · A boot as a chart: init's start times, and boot-timeline.py's chart, saved boots and self-test (boot-8, K259 step 1)

[The entry](journal/451-boot-8.md)

- `python3 -I tools/boot-timeline.py --self-test`: "boot-timeline: self-test passed" (also run by `tools/ready-check.py`).
- A boot's log has, after `[init] started: ...; supervising`, a line `[init] start times, ms since boot: NAME@MS ... end@MS`, one stamp per service started.
- `tools/boot-timeline.py IMAGE --chart` prints "the boot as a chart" with rows "firmware and loader", "kernel", "init starts NAME" and "shell".

---

## 452 · sysinfo-1's follow-up: the whole text, two keys listed, and the commit's day (sysinfo-1b, K227)

[The entry](journal/452-sysinfo-1b.md)

Start: `make run64`

| Type | You should see |
|---|---|
| `sysinfo` | `TheTaaJ 0.6 (x86_64), built` with the day of TheTaaJ's commit (`git log -1 --format=%cd`), not today |

---

## 453 · The system log never takes the last of the disk (logd-space-1)

[The entry](journal/453-logd-space-1.md)

Start: `make run64`

| Type | You should see |
|---|---|
| `logcheck flood 64` | `logcheck: flood: N lines, 64 KiB, written to the kernel log`; then `log -s logcheck -n 2` shows the last two flood lines |

---

## 454 · The AArch64 timer self-tests held to what a correct kernel prints after a host stall

[The entry](journal/454-selftest-bounds-1.md)

Boot tests (when tests run again): `aarch64-test` (every boot of it checks `timer_selftests`), `smp64-test` and `boot64-test` (x86's late-interrupt line).

A `note: ... host stall suspected` in a part's output is not a failure. Many in one night mean the host was busy; look at it as at `CPU 0 had no tick`.

---

## 455 · Job control, first part: job specs, `fg`, and Ctrl+Z sent (k45-prep-1)

[The entry](journal/455-k45-prep-1.md)

- `cargo test` in `lineedit/`: 25 pass (`jobs::tests`: job specs, the current and previous jobs, `fg` never taking a job that is over, signal keys reaching only the foreground job's running programs; Ctrl+Z at the prompt changing nothing). `cargo test` in `input/`: 80 pass (Ctrl+Z a signal key under ISIG only). `shell`, `term` and `serial` build for both CPUs.
- Boot tests for the night: `boot64-test` and `aarch64-test` (the jobs part: `fg %%`, Ctrl+Z said not to stop, Ctrl+C ending the job, `fg`, `bg`, `kill %?zz`; the `jobs` marks), `gui64-test` (the terminal's discipline).

---

## 456 · Job control, the kernel half: a process held stopped (k45-kernel-1)

[The entry](journal/456-k45-kernel-1.md)

- **Host tests:** `cargo test` in `kernel/abi` (68 pass) and `kernel/kernel64 --lib` (364 pass; `job::tests`: a stop and a continue told once, to one waiter of many, the newest change told, stops and continues racing, SIGKILL always ending a stopped process, SIGCONT letting every held thread go, system processes never stopped). The kernel checks for both CPUs.

### Boot tests for the night

- **`jobcheck`, new.** In any boot with the test disk, at the shell:
  ```
  with programs jobcheck
  ```
  Expect four `jobcheck: N passed` lines, then `jobcheck: all passed`, in about 6 seconds (check 1 holds 5 s). On both CPUs (`boot64-test`'s disk, `aarch64-test`). Also in the kernel's log, for each stop and continue: `[process] P "forever": stopped by SIGSTOP (K45)` and `continued (K45)`. Not yet in a `make` test's keys; the night adds them, or runs them by hand.
- **`boot64-test` and `aarch64-test`**, unchanged keys (`k45-prep-1`'s jobs part). `fg %%` on `forever sleep`, then Ctrl+Z, now **really stops** it. The shell still says "nothing is stopped yet" (its text, Track B's), so `EXPECT_JOBS` still matches. Ctrl+C then ends the stopped job at once (the choice above), and the test goes on as before. A hang at that point would mean the SIGINT did not end a stopped process.
- **Every boot:** init and the services start with `SPAWN_SYSTEM`. A failure there would be `starting init`/service errors (AccessDenied) at once. `smp64-test`, `boot64-uefi-test` and `gui64-test` cover it.
- **`debug-test`:** j57-4's rule is shared. A regression would show as a debugger's stop not let go, or a kill of a stopped process hanging.

---

## 457 · Job control: a wait that never waits - NOHANG (k45-kernel-2)

[The entry](journal/457-k45-kernel-2.md)

- **Host tests:** `kernel/abi` (68), `kernel/kernel64 --lib` (366; `job::tests` covers NOHANG answering at once with nothing pending, a stop told once and then nothing, and an end before news).

### Boot tests for the night

- **`with programs jobcheck`**, on both CPUs. Expect five `jobcheck: N passed` lines (the fifth is `NOHANG`), then `jobcheck: all passed`.
- Otherwise as `k45-kernel-1`'s journal says. The plain wait (no NOHANG) now looks before it blocks. A regression there would show as `jobcheck`'s checks 1-3 hanging, or the shell's jobs (k45-shell-1) not seeing a stop.

---

## 458 · Job control, the shell's half: Ctrl+Z, `fg`, `bg` (k45-shell-1)

[The entry](journal/458-k45-shell-1.md)

- **Host tests:**
  - `cargo test` in `lineedit`: 27 pass, among them a pipeline's state by the coordinator's rule and `bg`'s choice of job.
  - `cargo test` in `kernel/abi`: 69 pass (the wait kinds and `port::UNBIND` distinct).
  - The kernel checks for both CPUs.

### Boot tests for the night

**`boot64-test` (and `boot64-uefi-test`), the jobs keys changed.** After `forever sleep &`, `jobs`:

| Keys | Expect |
|---|---|
| `fg %%`, then Ctrl+Z | `[shell] ctrl+z: SIGTSTP to 1 program`, `[shell] job N stopped by SIGTSTP`, then on screen `[N]+ stopped  forever sleep` and the prompt (the `~` waits for `[shell] ran "fg %%"`) |
| `jobs` | `[N]+ stopped  forever sleep` |
| `bg` | `[shell] bg: job N continued (SIGCONT)`, `[N]+ forever sleep &` |
| `jobs` | `[N]+ running  forever sleep` |
| `fg`, then Ctrl+C | `[shell] fg: job N in the foreground`, `forever was stopped`, `[shell] fg: job N over, no job in the foreground` |
| `fg` | `fg: no current job` |
| `bg` | `bg: no current job` |
| `kill %?zz` | `kill: no such job` |

- The earlier `kill 3` and `kill 2` lines now end `[3] killed  forever yield` and `[2] killed  forever sleep > flog`. `EXPECT_JOBS` checks all of the above.
- In the kernel's log: `[process] P "forever": stopped by SIGTSTP (K45)` and `continued (K45)`.
- **A hang after Ctrl+Z** (the `~` never comes) would mean the stop was not seen. Look for `[shell] job N stopped` in the log: missing, the `JOB` wait did not wake; present, the prompt was not given back.

**By hand, any boot with the test disk:**
1. **A pipeline.** Type `forever sleep | wc`, then Ctrl+Z: `[N]+ stopped  forever sleep | wc` (both stopped). `kill %%` ends both: `[N] killed  ...` at the next prompt.
2. **A job ending while another is stopped** (the coordinator's detail 2). Run `forever sleep`, press Ctrl+Z, then type `write a b &`. The next prompt says `[M] done  write a b`; `jobs` shows only the stopped one.
3. **`exit` with stopped jobs.** In a second terminal (`terminal`), type `forever sleep`, Ctrl+Z, then `exit`: `exit: there are stopped jobs (jobs, fg, kill) - exit again ends them`, and the shell stays. Type `exit` again: `[shell] exit: ending stopped job N`, and the terminal closes. The kernel's log shows `forever` ended.
4. **Inside `$(...)`.** Type `echo $(forever sleep)`, then Ctrl+Z: `Ctrl+Z: a command inside $(...) or before a | cannot be stopped - it goes on; Ctrl+C ends it`. Ctrl+C ends it.
5. **`wait` with a stopped job:** after step 1's Ctrl+Z, `wait` returns at once.
6. **AArch64** (`aarch64-test`'s disk): step 1 and `fg`/`bg` as above.

---

## 459 · What the machine is, as files: /proc/cpuinfo, /proc/devices and /proc/version (sysinfo-2)

[The entry](journal/459-sysinfo-2.md)

- `cd fileserver && cargo test --release`: "90 passed".
- `make handles64-test`: "handles64-test passed", and "/proc (x86_64): 36 checks of uptime, meminfo, cpuinfo, stat, PID/status, self, exe and fd, version, devices and cpuinfo's description (K227), and the shell's cat /proc/uptime and /proc/version".
- `make aarch64-handles-test`: "aarch64-handles-test passed", with the same line for aarch64.

---

## 460 · The host's gdb debugging a program on TheTaaJ (debug-server-1)

[The entry](journal/460-debug-server-1.md)

- `cd gdbremote && cargo test` (also in `make kernel64-test`); `python3 tools/coverage.py gdbremote`.
- Run on TheJat-WSL, 2026-12-10, one at a time under `/tmp/taaj-test64.lock`: debugserver64-test passed, boot64-test passed, aarch64-test "all passed"; no gdb left running after them.
- `make debugserver64-test` (needs gdb on the host): "debugserver64-test passed"; gdb's session is `build/debugserver64.log.gdb`.
- By hand, under QEMU with `-netdev user,id=n0,hostfwd=tcp:127.0.0.1:1234-:1234`: on TheTaaJ, `debugserver --from 10.0.2.2 1234 PROGRAM`; on the host, `gdb PROGRAM-WITH-SYMBOLS`, then `target remote 127.0.0.1:1234`.

---

## 461 · A program started by debug or debugserver prints where it should (start-stdout-1)

[The entry](journal/461-start-stdout-1.md)

- `make debugserver64-test`: "debugserver64-test passed"; the log holds the program's three lines three times.
- Run on TheJat-WSL, 2026-12-10, one at a time under `/tmp/taaj-test64.lock`: debugserver64-test passed (`debugee: 36`, `debugee: written` and `debugee: to stderr` each 3 times in the log), boot64-test passed, aarch64-test "all passed", debug64-test passed.
- On TheTaaJ: `debug PROGRAM` - what the program prints is now on the serial line as well as the screen, and its errors on the screen as well as the log.

---

## 462 · debugserver on the kernel's new debugging calls (debug-server-2)

[The entry](journal/462-debug-server-2.md)

- `cd gdbremote && cargo test`; `python3 tools/coverage.py gdbremote`.
- Run on TheJat-WSL, 2026-12-11, one at a time under `/tmp/taaj-test64.lock`:
  - debugserver64-test passed, debug64-test passed, aarch64-test "all passed" (MaK-WSL's `stepcheck` passing in its self-test).
  - **Failing, in debug-kernel-2's own parts, merged here unchanged** (its journal left boot64 and aarch64 for the night, not run):
    - boot64-test, smp64-test, la57-64-test and boot64-uefi-test all stop at smp64's 20-CPU boot. There `stepcheck` fails every time (4 runs of 4): three times "the step flag showed in the registers" (stepcheck.rs line 131: RFLAGS.TF left in a stopped thread's registers after STEP), and once "the watchpoint's stop was not HARDWARE, slot 0 of its kind" (line 217). With fewer CPUs it passed in all 34 other boots that ran it.
    - aarch64-keys-test: `check-boot.sh`'s new "the mov ss check (CVE-2018-8897 ...)" is looked for on AArch64, where `heldback` (an x86 test) prints no such line.
  - Neither is changed here: the kernel's debug code and check-boot.sh are MaK-WSL's.
- `make debugserver64-test`: gdb's session is `build/debugserver64.log.gdb`.
- By hand, under QEMU with a forwarded port: on TheTaaJ, `debugserver --from 10.0.2.2 1234 PROGRAM`; on the host, `gdb PROGRAM`, `target remote 127.0.0.1:1234`, then `info threads`, `watch VAR`, `hbreak FUNCTION`, `stepi`.

---

## 463 · waitpid reports stopped and continued children (waitpid-events-1, K45)

[The entry](journal/463-waitpid-events-1.md)

- `make tcc64-test` and `make aarch64-tcc-test` run clib `with programs`. If "clib: job control not checked" appears, clib could not start its own children, and the test fails.
- clib's `job_control` has `alarm(60)` around it. If a stop is never reported, SIGALRM ends clib, and the test fails without hanging.
- boot64's debugger failure comes from the base branch (see above). Rerun boot64 once `k45-kernel-1` has a fix.

---

## 464 · The night's batch 2, built (night-b2)

[The entry](journal/464-night-b2.md)

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors, no warnings. The host tests: 493 pass, 2 ignored. `abi`'s tests: 74 pass.
- **`user`:** checked for x86-64, AArch64 and RISC-V, with only `play.rs`'s known warning.
- **`libc`:** checked for all three CPUs.
- **The rest:** `make idl-check`, `tools/lanes-check.py`, `tools/marker-check.py`, `tools/journal-check.py`.
- **`ready-check --full`:** run under the test lock.
- **For the night:** order.md's tests for batch 2, as one `make test64` on `night-b2`.
- **The FP self-test fix (Bugs, above),** in `~/scratch-taaj/b2fix`, booted under the test lock. Every boot printed `[selftest] fpu: new threads start with the reset FP state; two threads on one CPU kept their ... vector registers and rounding modes across 8 and 8 switches`:
  - `make smp64-test` (20, 2 and 1 CPUs) on all three of the PC's save modes:
    - KVM, QEMU's default CPU: FXSAVE (512 bytes);
    - KVM, `TAAJ_CPU=host`: XSAVEC (832 bytes);
    - TCG (`TAAJ_ACCEL=tcg`), `TAAJ_CPU=max`: XSAVE (832 bytes);
    - TCG, QEMU's default CPU: FXSAVE.
  - `make aarch64-test`: all passed, with 33 boots showing the fpu line.
  - `make kernel64-test`: everything passed. The kernel's host tests were 493 passed, 2 ignored. `libc-test` was run with LLVM 18.1.3 on `PATH`: this machine's `make` wrapper does not cover a tree under `~/scratch-taaj`, and LLVM 21 has no sanitizer runtimes here.
  - `cargo check --release` for AArch64, RISC-V and LoongArch, and the x86-64 kernel built by the boots: no errors, no warnings.

---

## 465 · ctest's lost child: a signal handler that waited for its own thread's lock, and an end told in the wrong order (wake-lost-1)

[The entry](journal/465-wake-lost-1.md)

- `make wake64-test` (in `test64`): 3000 children, about 30 s of boot (20000 took under 2 minutes with the build); `WAKE_CHILDREN=N` for more. It fails with "did not reap all" and the last progress line if the parent hangs. "SIGCHLDs that came before their child could be reaped: N" should say 0.
- On night-b2 as it is, every boot panics in the FP self-test (bug 3) until that is fixed.
- `cargo test --lib` in `kernel/kernel64` runs `ends::`'s three tests (about a second).

## Merged forward (2026-12-12)

`night-b2` was moved: its FP self-test fix (TheKernel 7a6f2cb), then `main` merged in, with batches 1 and 3 and the test disks' sizes worked out (TheKernel d239df3, TheTaaJ bb57b828). This branch was built on the old `night-b2`, so `night-b2`, already merged forward, was merged into it, in both repositories (a fast-forward push, nothing forced). It merged with no conflict; wake-test's disk is its own (8 MiB).

---

## 466 · Indexes and queries: files found by their attributes, TaajFS version 11 (query-1)

[The entry](journal/466-query-1.md)

- `make query64-test`: "query64-test passed". Its logs are `build/query64.log.x86_64` and `.aarch64`, with each disk's `fsck` beside them.
- On TheTaaJ: `index make -t int32 rating`, `attr set -t int32 FILE rating 5`, `query 'rating > 3'`, `query -d DIR 'from == "a*" && size > 100'`, `index`, `index rm rating`.
- On the host: `tfstool mkindex IMAGE NAME TYPE`, `tfstool indexes IMAGE`, `tfstool query IMAGE DIR QUERY`.

---

## 467 · Live queries: a query that stays open (live-1)

[The entry](journal/467-live-1.md)

- `make live64-test`: "live64-test passed". Its logs are `build/live64.log.x86_64` and `.aarch64`, with each disk's `fsck` beside them.
- On TheTaaJ: `index make -t int32 rating`, then `query -l 'rating > 3'` in one shell, and `attr set -t int32 FILE rating 5` in another.

---

## 468 · Queries from C: fs_query.h, fs_index.h and fs_attr.h (query-c-1)

[The entry](journal/468-query-c-1.md)

- `make boot64-test`: the line "library: 321 checks, all passed" in `build/serial64.log`.
- From C on TheTaaJ: `#include <fs_query.h>`, `fs_open_query("/", "rating > 3", 0)`, and `readdir` the result.

---

## 469 · Indexes as B+trees: TaajFS version 12 (index-tree-1)

[The entry](journal/469-index-tree-1.md)

- `cd taajfs && cargo test`: "206 passed". `a_change_to_a_big_index_writes_a_few_blocks_of_it_not_all` compares the blocks one change writes.
- `make query64-test`: the disks are made at version 12 by `tfstool mkindex`, and `tfstool fsck` checks the trees after the boot.

---

## 470 · The names map by directory: TaajFS version 13 (names-tree-1)

[The entry](journal/470-names-tree-1.md)

- `cd taajfs && cargo test`: "214 passed". `renaming_a_directory_writes_two_records_not_every_path_under_it` compares the blocks a rename writes.
- `make query64-test`: the disks are made at version 13, and `tfstool fsck` checks the names tree after the boot.

---

## 471 · A file's own name, size and time indexed: TaajFS version 14 (own-index-1)

[The entry](journal/471-own-index-1.md)

- `cd taajfs && cargo test`: "217 passed". `a_files_own_name_size_and_time_are_indexed_and_kept_true_by_every_change` walks each change.
- `make query64-test`: "20 answers as they should be" on each CPU; its disk is version 14 after the boot.

---

## 472 · Snapshots of a TaajFS volume (snap-1)

[The entry](journal/472-snap-1.md)

- `cd taajfs && cargo test`: "224 passed".
- `tfstool snapshot v.img take before`, a change, `tfstool snapshot v.img get before a` gives the old contents; `tfstool fsck v.img` says "version 15" and "clean".

---

## 473 · A copy of every metadata block, and mending from it (copies-1)

[The entry](journal/473-copies-1.md)

- `cd taajfs && cargo test`: "228 passed".
- `tfstool copies v.img`, a byte of a metadata block flipped, then `tfstool fsck v.img`: "mended from its copy - block N is not what was written ...; its copy, block M, is - read from it". `tfstool fsck v.img --repair`, then "clean".

---

## 474 · Names of 255 bytes, a free map of two levels, and resizing (names255-1)

[The entry](journal/474-names255-1.md)

- `cd taajfs && cargo test`: "244 passed".
- `tfstool grow v.img 10000`, then `tfstool fsck v.img`: "clean". `tfstool shrink v.img 5000`: "shrink: 10000 -> 5000 blocks". A shrink over used blocks: "N blocks at or past the new end are in use".

---

## 475 · TRIM, quotas per owner, and compressed files (trim-1)

[The entry](journal/475-trim-1.md)

- `cd taajfs && cargo test`: "264 passed".
- `tfstool quota v.img 0 100 5`, then a `put` past it: "put: owner 0 would be past its quota". `tfstool compress v.img log`: "compress: log: 35 blocks saved".

---

## 476 · DISCARD in the block protocol: TRIM through virtio-blk, NVMe and AHCI (blk-discard-1, for J117)

[The entry](journal/476-blk-discard-1.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- Host tests:
  - `nvme`: 26, with `a_discard_deallocates_the_whole_blocks_inside_it` (the simulator takes Dataset Management only from a controller that says it has it, zeroes the range, and checks one range with Deallocate).
  - `ahci`: 28, with `a_discard_is_a_trim_of_ranges` (ranges split at 65535, the limits, the simulator zeroing each range, an error past the end and the port going on).
  - `protocols`: 41 (version 3's `Described` and `Discard` match `abi::block`).
  - `abi`: 62. `virtio`: 26.
  - `idl check`: clean.
- `cargo check --release` of blk, ahci, nvme and discardcheck: clean.
- Boot: `make discard64-test` (new; KVM, under the test lock) passed on its first run:
  - `[blk] takes discards: up to 4194303 sectors each, aligned to 1` (the system disk's too);
  - `[nvme] takes discards: Dataset Management, in blocks of 512 bytes`;
  - `[ahci] takes discards: TRIM, up to 4194240 sectors each`;
  - `[discardcheck] install.disk`, `.2` and `.3`, each: `2048 sectors from 4096 discarded; the wrong ones refused`, then `3 disk(s), every check held`;
  - each image zeros in sectors 4096-6143 and unchanged elsewhere: `discard: blk, nvme and ahci each threw away 2048 sectors, and nothing else`.
- Regression, as the protocol and blk changed every boot: `make boot64-test aarch64-test` passed (x86 PCI and AArch64 MMIO virtio-blk).

---

## 477 · TRIM on TheTaaJ's own disks (trim-2)

[The entry](journal/477-trim-2.md)

- `cd taajfs && cargo test`: "266 passed".
- `make trimdisk64-test`: "trimdisk: blk: 495 of the pattern's 512 blocks are zeros again, no copy's block left; fsck clean", the same for nvme with 493, then "trimdisk64-test passed".

---

## 478 · Names of 255 bytes for programs: the file protocol's version 2 (names255-2)

[The entry](journal/478-names255-2.md)

- `cd fileserver && cargo test`: "95 passed".
- `make longnames64-test`: "names255: clong's checks passed; the shell removed and renamed names of 255 bytes; the host read P back; fsck clean", then "longnames64-test passed".

---

## 479 · How full a volume is: SPACE, statvfs and df (df-1)

[The entry](journal/479-df-1.md)

- `cd fileserver && cargo test --release`: "95 passed".
- `make mnt64-test`: "mnt: whole: read, written, its size said by df, and clean by fsck.fat", the same for "parted", then "mnt64-test passed".
- `make aarch64-mnt-test`: the same lines and "aarch64-mnt-test passed".

---

## 480 · A scrub on TheTaaJ: the file service reads every metadata block with its copy, and mends (copies-2)

[The entry](journal/480-copies-2.md)

- `cd taajfs && cargo test scrub`: "5 passed".
- `make scrub64-test`: "scrub64-test passed", after "scrub: d/kept.txt read whole through two damaged blocks; scrub mended both".
- On TheTaaJ, on a disk with copies: `scrub` prints `scrub: N metadata blocks read with their copies; 0 mended, 0 lost, 0 unknown`.

---

## 481 · TRIM, quotas and growth on TheTaaJ (fstools-1)

[The entry](journal/481-fstools-1.md)

- `cd fileserver && cargo test`: "103 passed". `cd taajfs && cargo test`: "272 passed".
- `make fstools64-test`: the line above, then "fstools64-test passed".
- boot64, aarch64, ahci64, nvme64, usb64, aarch64-pci, aarch64-noncoherent, aarch64-its, mnt64, aarch64-mnt, fstools64, kill64, scrub64, trimdisk64, packages64: each "passed".

---

## 482 · Small files in their inodes - TaajFS version 19 (inline-1)

[The entry](journal/482-inline-1.md)

- `cd taajfs && cargo test`: "277 passed". `cd fileserver && cargo test`: "103 passed".
- boot64, aarch64, query64, scrub64, kill64: each "passed".
- And the boot tests that read their disks back on the host: attrs64, live64, times64, pipe64, packages64, fsbench64, trimdisk64, fstools64, longnames64: each "passed".
- After the raise moved to the first small write, run again one at a time under the lock: boot64, aarch64, query64 and those nine, each "passed". boot64's disk after the boot: version 19, 48 files `(inline)`, raised by the small files the boot writes.

---

## 483 · A TaajFS volume id - version 20 (volid-1)

[The entry](journal/483-volid-1.md)

- `cd taajfs && cargo test`: "281 passed". `cd fileserver && cargo test`: "105 passed". `make tfscheck`: "crosscheck passed", "gpt-check passed".
- boot64, aarch64, kill64, mnt64, fstools64: each "passed".

---

## 484 · The scrub's walk in steps (scrub-steps-1)

[The entry](journal/484-scrub-steps-1.md)

- `cd taajfs && cargo test`: "285 passed". `cd fileserver && cargo test`: "105 passed".
- boot64, aarch64, scrub64: each "passed".

---

## 485 · The night's batch 4, built (night-b4)

[The entry](journal/485-night-b4.md)

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors, no warnings. The host tests: 493 pass. `abi`: 74 pass.
- **`user`:** checked for x86-64, AArch64 and RISC-V, with only `play.rs`'s known warning.
- **`libc`:** checked for x86-64 and AArch64.
- **Host tests:**
  - `protocols` 41, `taajfs` 285, `fileserver` 110;
  - `ahci` 29 (three warnings in its tests, from older commits: none from this batch);
  - `tfstool-rs` 12, `usb` 37.
- **The rest:** `make idl-check`, `tools/lanes-check.py`, `tools/marker-check.py`, `tools/journal-check.py`; `tools/ready-check.py --full` under the test lock.
- **The night's boot tests** (order.md): their journals' (`taajfs`, `snap`, `copies`, `trim`, `fstools`, `inline`, `volid`, `scrub`); `boot64-test`, `aarch64-test`; `kernel64-test` (taajfs's host tests); and `discard64-test` (blk-discard-1).

## Merged forward (2026-12-12)

Batches 1 and 3 went into `main`, and `night-b2` was moved: the FP self-test fix (TheKernel 7a6f2cb), then `main` merged in (TheKernel d239df3, TheTaaJ bb57b828). This batch was built on the old `night-b2`, so `origin/night-b2` was merged into it, in both repositories (a fast-forward push, nothing forced).

- **`ab-test.sh`:** this batch made the EFI system partition 24 MiB, and `main` 32 MiB, for the same reason: `kernels try` needs room for a third kernel. Main's 32 MiB is kept, as `install` makes it, with a sentence about the 24.
- **`fstools-test.sh`** (fstools-1, this batch) had the test disk's size written in: 4096 blocks, grown to 5120, `df` 16 and 20 MiB. It now works the size out from the image, as `main`'s ahci, nvme, usb and aarch64-pci tests do since night-b3, and grows it by 1024 blocks.
- `TEST_DISK_BLOCKS` 4096, the HTTP and languages disks' 5120, tcc's 48 MiB and escape's `NOT_RANDOM_TOO` are `main`'s. No other test of this batch writes a disk size in.

---

## 486 · exFAT, read only (exfat-1)

[The entry](journal/486-exfat-1.md)

- `cd fat && cargo test`: "30 passed".
- `make fatcheck` (with exfatprogs installed): ends with `exfat-check: 67 checks, fsck.exfat and dump.exfat agree (49 volumes of the tests', 6 of mkfs.exfat's)`; without it, `exfat-check: mkfs.exfat is not installed (sudo apt install exfatprogs): not checked`.
- `python3 tools/coverage.py fat`: `fat 94.0% ... 93`, at its floor.

---

## 487 · exFAT at /mnt, read only (exfat-2)

[The entry](journal/487-exfat-2.md)

- `cd fileserver && cargo test exfat`: "5 passed".
- `make mnt64-test`: after the FAT boots, `mnt-exfat: whole: read, every change refused, the disk unchanged`, `mnt-exfat: parted: ...`, then `mnt64-test passed`.
- `make aarch64-mnt-test`: the same on AArch64.

---

## 488 · exFAT written (exfat-3)

[The entry](journal/488-exfat-3.md)

- `cd fat && cargo test exfat::write_tests`: "11 passed".
- `make fatcheck` (exfatprogs installed): ends with `exfat-check: 207 checks, ... 5 written; 60 cut off, 18 of them mended by fsck.exfat -y`.
- `make mnt64-test`: after the FAT boots, `mnt-exfat: whole: written by the machine, clean by fsck.exfat, read back as written`, `mnt-exfat: dirty: read only, and said why; read, every change refused, the disk unchanged`, then `mnt64-test passed`. `make aarch64-mnt-test`: the same on AArch64.

---

## 489 · ext4, read only (ext4-1)

[The entry](journal/489-ext4-1.md)

- `cd ext4 && cargo test`: "4 passed" twice (unit, volumes); without e2fsprogs the volume tests say so and pass.
- `make ext4check`: ends with `ext4-check: 21230 checks, mkfs.ext4's volumes read back as the tree they were made from`.
- `make mnt64-test`: after the FAT and exFAT boots, `mnt-ext4: read through a Linux partition - a hashed directory, a deep tree, fast and slow links - every change refused, the disk unchanged`, then `mnt64-test passed`. `make aarch64-mnt-test`: the same on AArch64.

---

## 490 · NTFS, read only (ntfs-1)

[The entry](journal/490-ntfs-1.md)

- `cd ntfs && cargo test`: "4 passed" and "3 passed"; without ntfs-3g or FUSE the volume tests say so and pass.
- `make ntfscheck`: ends with `ntfs-check: 6099 checks, ntfs-3g's volumes read back as the tree put on them`.
- `make mnt64-test`: after the FAT, exFAT and ext4 boots, `mnt-ntfs: read through a partition of type 0x07 - names in any case, an index of several levels, a link, a hard link, a compressed file - every change refused, the disk unchanged`, then `mnt64-test passed`. `make aarch64-mnt-test`: the same on AArch64.

---

## 491 · Long names on other systems' volumes (longnames-stores-1)

[The entry](journal/491-longnames-stores-1.md)

- `cd fileserver && cargo test long_names`: "4 passed".
- `cd fat && cargo test cut_off`: "2 passed".
- `make mnt64-test`: each kind's step ends as before; the FAT, exFAT, ext4 and NTFS boots also read `kept for the host` from a name of 255 bytes, and the FAT and exFAT ones make, rename and remove one, which mtools and fattool find on the host.

---

## 492 · Small files measured beside Linux's ext4, and TaajFS's block check made four times faster (smallfiles-1)

[The entry](journal/492-smallfiles-1.md)

- `make smallfiles64-test`: the table, with `smallfiles64-test passed`. `QUICK=1 make smallfiles64-test` runs only the PC with 1000 files. It takes 10-30 minutes, with a Linux guest when the WSL kernel is there.
- `cd fileserver && cargo run --release --example smallfiles`: TaajFS's code alone on the host, with the blocks and flushes per file.
- On TheTaaJ, with `fsbench` on the disk: `with files fsbench small 100 1000`. It prints two `fsbench: small 100 B x 1000:` lines (the steps, and a request's floor) and `fsbench: TaajFS's code here, ...`.
- `cd taajfs && cargo test block_check`: 3 tests.

---

## 493 · Where a file request's time goes in the file service, and a lookup six times faster (smallfiles-2)

[The entry](journal/493-smallfiles-2.md)

- `QUICK=1 TIMES=1 make smallfiles64-test`: the summary ends with `[fs] times, KIND xN: receive ..., top ... us each` lines. Without `TIMES`, no such line appears in the log.
- On TheTaaJ: with `etc/fs-times` on the disk (`tfstool put DISK etc/fs-times FILE`), `fs` says `[fs] times: on (etc/fs-times is there) - ...; a clock read costs N ns` at boot, and a line per kind of request every 1000 requests.
- The `fs` ready line says the cache's size: `a cache of 3774 blocks` on the 512 MiB test machine.
- `cd fileserver && cargo test one_walk held`, `cd taajfs && cargo test cache`.

---

## 494 · A file made by OPEN, answered before its commit - built, measured, and left off (smallfiles-3)

[The entry](journal/494-smallfiles-3.md)

- `cd fileserver && cargo test made committed power_cut last_opened`: the four new tests.
- `QUICK=1 DEFER=1 TIMES=1 make smallfiles64-test`:
  - `[fs] files made by OPEN answered before their commit (etc/fs-defer is there)` at boot;
  - `OPEN xN: ...; N answered before a commit of what was held` in the times.
- Without `DEFER`, no such line appears, and every OPEN is answered after its commit, as before.
- On TheTaaJ: a C program's `fsync` returns after one request on its file (`basics64-test`).

---

## 495 · A closed watch let go when it is closed (watch-sweep-1)

[The entry](journal/495-watch-sweep-1.md)

- `cd fileserver && cargo test watch`.
- `make watch64-test`:
  - `change notification (x86_64): watchcheck: N checks passed; a closed watch let go at once (100 channels before and after)`;
  - the AArch64 line too.
- On TheTaaJ: `ps`, then `with files watchcheck quiet`, then `ps` again, then `with files watchcheck quiet`, then `ps`. The last two counts are the same.

---

## 496 · The deferred create's slowdown, bisected to its one commit - and left off (smallfiles-4)

[The entry](journal/496-smallfiles-4.md)

- `QUICK=1 TIMES=1 make smallfiles64-test`, with and without `DEFER=1`: the times lines end in `N blocks read each, M of them from the disk`.
- The bisect's builds were one-line changes, not committed. Their results are in the table above.

---

## 497 · A file's whole contents in one request (write-whole-1)

[The entry](journal/497-write-whole-1.md)

- `cd taajfs && cargo test`: "286 passed". `cd fileserver && cargo test`: "107 passed".
- `make idl-check`: "every protocol is what idl/ says".
- boot64, aarch64, fsbench64, tools64, watch64: each "passed". boot64's first run failed on the known stale screen ("4901 sampled pixels of text, more than the 700 a cleared screen should have", the line after `cat`'s 300 not run), as MaK-WSL has seen; the rerun passed.

---

## 498 · A big copy in few commits (cp-big-1)

[The entry](journal/498-cp-big-1.md)

- `cd fileserver && cargo test`: "109 passed".
- cpbig64: "cp of 16 MiB: 8 commits between the marks …; the copy is the file", "passed".
- boot64, aarch64, tools64: each "passed".

---

## 499 · A big read in few requests (cp-big-2)

[The entry](journal/499-cp-big-2.md)

- `cd fileserver && cargo test`: "112 passed". `make idl-check`: "every protocol is what idl/ says".
- cpbig64: "wc of 16 MiB (reading alone): took 0.07 s", "passed".
- boot64, aarch64, tools64, fsbench64: each "passed".

---

## 500 · C's big reads in few requests (fread-big-1)

[The entry](journal/500-fread-big-1.md)

- clib: "library: 336 checks, all passed" in boot64 (321 before, 15 new); "321 checks" from the clib tcc builds on TheTaaJ in tcc64, "327" in aarch64-tcc.
- cpbig64: "C, one fread of 16 MiB: took 0.06 s; read() of 1 MiB at a time: took 0.06 s; the file's bytes both ways", "passed".
- tcc64, aarch64-tcc, boot64, pipe64: each "passed".

---

## 501 · Every clib run adds up to the same whole (clib-count-1)

[The entry](journal/501-clib-count-1.md)

- tcc64: "library: 321 checks, all passed", "library: and 21 skipped, said above: 342 in all".
- boot64: "library: 336 checks, all passed", "library: and 6 skipped, said above: 342 in all".

---

## 502 · The night's batch 5, built (night-b5)

[The entry](journal/502-night-b5.md)

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors, no warnings. The host tests: 493 pass. `abi`: 74 pass.
- **`user`:** checked for x86-64, AArch64 and RISC-V, with only `play.rs`'s known warning (`Format`).
- **`libc`:** checked for x86-64 and AArch64.
- **Host tests:** `protocols` 41, `taajfs` 289 (one warning in a test from TheJat-WSL's branches: an unneeded `mut`), `fileserver` 145, `fat` 44, `ext4` 8, `ntfs` 7, `tfstool-rs` 12.
- **The rest:** `make idl-check`, `tools/lanes-check.py`, `tools/marker-check.py`, `tools/journal-check.py`; `tools/ready-check.py --full` under the test lock.
- **The night's boot tests** (order.md): their journals' (exFAT, ext4, NTFS, long names, small files, watch sweep, write-whole, cp-big); `boot64-test`, `aarch64-test`, `mnt64-test`, `longnames64-test`; `kernel64-test` (the host tests).

## Merged forward (2026-12-12)

`night-b2` was moved: its FP self-test fix (TheKernel 7a6f2cb), then `main` merged in, with batches 1 and 3 and the test disks' sizes worked out (TheKernel d239df3, TheTaaJ bb57b828). This batch was built on the old `night-b2`, so `night-b4`, already merged forward, was merged into it, in both repositories (a fast-forward push, nothing forced). It merged with no conflict; no test of this batch writes a disk size in.

---

## 503 · A stream's bytes through shared rings (net-rings-1)

[The entry](journal/503-net-rings-1.md)

Start: `make run64`

| Type | You should see |
|---|---|
| `netbench` against `netbench-host.py` (`make netbench64-test`) | each TCP line ending `(rings)`, loopback `(rings, rings)` |
| `httpd`, fetched from the host (`make http64-test`) | the 1 MiB file whole, through rings |

---

## 504 · /etc/hosts and localhost before DNS (hosts-1)

[The entry](journal/504-hosts-1.md)

Start: `make run64`

| Type | You should see |
|---|---|
| `cnet resolve localhost` | `cnet: localhost is 127.0.0.1, port 80` |
| `append /etc/hosts 127.0.0.1 here.test`, then `cnet resolve here.test` | `cnet: here.test is 127.0.0.1, port 80` |
| `cnet loop here.test` | `cnet: loop here.test: 127.0.0.1, 15 bytes across` |

---

## 505 · IPv6's addresses, names of addresses, and DNS over TCP (dns6-1)

[The entry](journal/505-dns6-1.md)

Start: `make run64`

| Type | You should see |
|---|---|
| `cnet addrs localhost any 10.0.2.3:53` | `cnet: addrs localhost any: 127.0.0.1 ::1` |
| `cnet name 127.0.0.1 10.0.2.3:53` | `cnet: name 127.0.0.1: localhost` |
| `cnet host localhost 10.0.2.3:53` | `cnet: host localhost: localhost, 127.0.0.1` |

---

## 506 · Wi-Fi above the card: frames, WPA2's handshake and CCMP (wifi-1)

[The entry](journal/506-wifi-1.md)

- `cd wifi && cargo test` (also in `make kernel64-test`); `python3 tools/coverage.py wifi`.
- `cd crypto && cargo test --release --features c,audited`; `make crypto-ct-test`.
- boot64-test and aarch64-test were run under `/tmp/taaj-test64.lock`; results are in the commit message.
- `tools/ready-check.py` will find three unnumbered journal entries on this branch (lanes-1's, spawn-1's and this one) until those two are merged and numbered.

---

## 507 · WPA3's SAE: commit and confirm on P-256 (wifi-2)

[The entry](journal/507-wifi-2.md)

- `cd wifi && cargo test` (also in `make kernel64-test`); `python3 tools/coverage.py wifi`.
- `cd crypto && cargo test --release --features c,audited`; `make crypto-ct-test`.
- boot64-test and aarch64-test were run under `/tmp/taaj-test64.lock`; results are in the commit message.
- `tools/ready-check.py` will find this branch's unnumbered entries (lanes-1's, spawn-1's, wifi-1's and this one) until the earlier ones are merged and numbered.

---

## 508 · TLS with the public web's certificates: RSA and ECDSA (tls-2)

[The entry](journal/508-tls-2.md)

- `cd crypto && cargo test --release --features c,audited`; `make crypto-ct-test`.
- `cd tls && cargo test --features audited` (the OpenSSL tests need `openssl` on the host; they say so when it is missing).
- `make tls64-test` and `make aarch64-tls-test`: "tls64-test passed" and "aarch64-tls-test passed"; their logs are `build/tls64.log` and `build/aarch64/tls.log`, with s_server's beside them.
- Run on TheJat-WSL, 2026-12-10, one at a time under `/tmp/taaj-test64.lock`, after bug 3's fix:
  - tls64-test passed;
  - aarch64-tls-test passed;
  - boot64-test passed;
  - aarch64-test "all passed" (its "KERNEL STACK OVERFLOW" lines are the fault-stack boots, on purpose);
  - tcp64-test passed (its `tlsget`, with the Ed25519 chain, through the changed client).
- After each of them, no `openssl s_server` was left running (`pgrep -x openssl` found none), and no lock holder was this tree's.
- On TheTaaJ: `tlsget ADDRESS PORT NAME ROOT.der` with an RSA or ECDSA root.
- `tools/ready-check.py` will find this branch's unnumbered entries (lanes-1's, spawn-1's, wifi-1's, wifi-2's and this one) until the earlier ones are merged.

---

## 509 · TLS servers with ECDSA P-256 keys (tls-3)

[The entry](journal/509-tls-3.md)

- `cd crypto && cargo test --release --features c,audited`; `make crypto-ct-test`.
- `cd tls && cargo test --features audited` (the OpenSSL tests need `openssl` on the host).
- `make tls64-test` and `make aarch64-tls-test`: s_client's view of the machine's server is `build/tls64.log.sclient` (and aarch64's).
- Run on TheJat-WSL, 2026-12-10, one at a time under `/tmp/taaj-test64.lock`: tls64-test and aarch64-tls-test passed - on both CPUs s_client said "Verify return code: 0 (ok)", "Peer signature type: ecdsa_secp256r1_sha256" and got the page - crypto-ct-test passed, boot64-test passed, aarch64-test "all passed"; no openssl left after them.
- On TheTaaJ: `tlsserve 8443 1 ec-leaf.pk8.der ec-leaf.der ec-intermediate.der`; from another machine, `openssl s_client -connect ADDRESS:8443 -CAfile ec-root.pem -servername taaj.test`.

---

## 510 · ECDH on P-256 (p256-ecdh-1)

[The entry](journal/510-p256-ecdh-1.md)

- `cd crypto && cargo test --release --features c,audited`; `make crypto-ct-test`.
- `cd crypto && python3 tools/vectors.py --ecdh DIR` remakes the two files from `KAS_ECC_CDH_PrimitiveTest.txt` (in NIST's `ecccdhtestvectors.zip`) and Wycheproof's `testvectors_v1/ecdh_secp256r1_ecpoint_test.json`, both put in DIR.
- Run on TheJat-WSL, 2026-12-11, one at a time under `/tmp/taaj-test64.lock` (touched-parts: crypto-ct, boot64, aarch64): crypto-ct-test passed, boot64-test passed ("disk check: all 10 checks passed"), aarch64-test "all passed".

---

## 511 · P-256 points in SEC 1's formats, and key pairs (p256-points-1)

[The entry](journal/511-p256-points-1.md)

- `cd crypto && cargo test --release --features c,audited`; also in debug, as coverage does; `make crypto-ct-test`.
- Run on TheJat-WSL, 2026-12-11, one at a time under `/tmp/taaj-test64.lock`, beside MaK-WSL's test night (touched-parts: crypto-ct, boot64, aarch64): crypto-ct-test passed, boot64-test passed ("crypto: 50 checks, all passed", "disk check: all 10 checks passed"), aarch64-test "all passed".

---

## 512 · The night's batch 6, built (night-b6)

[The entry](journal/512-night-b6.md)

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors, no warnings. The host tests: 493 pass. `abi`: 74 pass.
- **`user`:** checked for x86-64, AArch64 and RISC-V, with only `play.rs`'s known warning (`Format`).
- **`libc`:** checked for x86-64 and AArch64.
- **Host tests:** `protocols` 41, `net` 145, `ring` 11, `wifi` 29, `tls` 38 (with `audited`), `crypto` 57 (`--release --features c,audited`, as the Makefile runs them).
- **The rest:** `make idl-check`, `tools/lanes-check.py`, `tools/marker-check.py`, `tools/journal-check.py`; `tools/ready-check.py --full` under the test lock.
- **The night's boot tests** (order.md): `tcp64-test`, `net64-test`, `route64-test`, `tls64-test`, `aarch64-tls-test`, `crypto-ct`, `boot64-test`, `aarch64-test`; their journals' (hosts, DNS over IPv6, the rings).

## Merged forward (2026-12-12)

`night-b2` was moved: its FP self-test fix (TheKernel 7a6f2cb), then `main` merged in, with batches 1 and 3 and the test disks' sizes worked out (TheKernel d239df3, TheTaaJ bb57b828). This batch was built on the old `night-b2`, so `night-b5`, already merged forward, was merged into it, in both repositories (a fast-forward push, nothing forced). It merged with no conflict; this batch's test disks are BOOT_TEST_DISK_BLOCKS, which main keeps.

---

## 513 · Python on TheTaaJ: CPython 3.14.4, built in one program

[The entry](journal/513-python-1.md)

- `make python64-test`: "python on TheTaaJ (x86_64) ran: -c, a script whose 26 lines are the host's Python's, the files it wrote, and a traceback with exit code 1".
- `make aarch64-python-test`: the same on AArch64.
- On TheTaaJ: `python3 -c "import sys; print(sys.platform)"` says `thetaaj`.

---

## 514 · CMake on TheTaaJ (cmake-1)

[The entry](journal/514-cmake-1.md)

- `make libc-test`: "unix: 340 checks, all the same as the host's or as POSIX says".
- `make cmake64-test`: "cmake on TheTaaJ (x86_64) configured a project with tcc (TinyCC), ninja built it and it ran; cmake -P and -E too", then "cmake64-test passed".

---

## 515 · cargo on TheTaaJ (cargo-1)

[The entry](journal/515-cargo-1.md)

- `make cargo64` (needs `make rustc64` first, and rustup's 1.100.0): "CARGO .../cargo (33 MB)".
- `make cargo64-test CARGO_LLD=<lld for TheTaaJ>`: "cargo 1.100.0 on TheTaaJ built hello with itoa from vendor/ (offline), it ran; nothing built again; cargo test passed".

---

## 516 · Advisory file locks (locks-1)

[The entry](journal/516-locks-1.md)

- `cd fileserver && cargo test`: "93 passed".
- `make tcc64-test`: clib's checks, the two-program ones among them.
- `make cargo64-test CARGO_LLD=<lld for TheTaaJ>`: "cargo64-test passed", with no "database is locked" in its log.

---

## 517 · Locks: hard links, and EINTR (locks-2)

[The entry](journal/517-locks-2.md)

- `cd fileserver && cargo test`: "96 passed".
- `make tcc64-test`: clib's checks, the EINTR ones among them.

---

## 518 · WNOHANG tells stops and continues too (waitpid-events-2, K45)

[The entry](journal/518-waitpid-events-2.md)

- `make tcc64-test` and `make aarch64-tcc-test` run clib `with programs`. `job_control`'s `alarm(60)` still guards against a hang.
- Run on TheJat-WSL, 2026-12-11, one at a time under `/tmp/taaj-test64.lock`, after MaK-WSL's test night released it: tcc64-test and aarch64-tcc-test passed (clib "library: 296 checks, all passed" twice, job control checked), basics64-test passed (33 checks of the clock, signals and fsync), pipe64-test passed (119 checks).

---

## 519 · LLDB debugs TheTaaJ programs (lldb-1)

[The entry](journal/519-lldb-1.md)

- `cd gdbremote && cargo test --release`.
- `make lldb64-test` and `make aarch64-lldb-test` need lldb on the host: `sudo apt install lldb`, or `LLDB=…/bin/lldb LLDB_LIBRARY_PATH=…/lib` for one unpacked with `dpkg -x`. Without it they fail with that message, as debugserver64-test does without gdb.
- LOG.lldb is lldb's output, LOG.packets every packet, LOG the machine's.
- Run on TheJat-WSL, 2026-12-11, one at a time under `/tmp/taaj-test64.lock`, beside MaK-WSL's test night (touched-parts: lldb64, aarch64-lldb, boot64, aarch64; and debugserver64, tcc64 and aarch64-tcc, for the gdb path and the new `_start` in every C program):
  - lldb64-test and aarch64-lldb-test passed, with lldb 21.1.8;
  - debugserver64-test passed: the gdb path is unchanged;
  - aarch64-test "all passed"; tcc64-test and aarch64-tcc-test passed.
  - boot64-test failed in the 20-CPU boot, at the debugger self-test: stepcheck's "the step flag showed in the registers" and "the watchpoint's stop was not HARDWARE, slot 0 of its kind". debug-server-2, this branch's base, fails there the same way. It is MaK-WSL's debug-kernel-2 stepcheck (the kernel is debug-server-2's, unchanged here) and was reported with debug-server-2.

---

## 520 · The night's batch 7, built (night-b7)

[The entry](journal/520-night-b7.md)

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors, no warnings. The host tests: 493 pass. `abi`: 74 pass.
- **`user`:** checked for x86-64, AArch64 and RISC-V, with only `play.rs`'s known warning (`Format`).
- **`libc`:** checked for x86-64, AArch64 and RISC-V.
- **C:** `clib.c` and `basics.c` pass `clang -fsyntax-only` with TheTaaJ's x86-64 flags (`-Wall -Wextra -Werror`). RISC-V's `_start` assembled alone with clang 18.
- **Host tests:** `protocols` 41, `fileserver` 154 (locks.rs's among them).
- **The rest:** `make idl-check`, `tools/lanes-check.py`, `tools/marker-check.py`, `tools/journal-check.py`; `tools/ready-check.py --full` under the test lock.
- **The night's boot tests** (order.md): `python64-test`, `aarch64-python-test`, `cargo64-test`, `cmake64-test`, `aarch64-cmake-test`, `tcc64-test`, `aarch64-tcc-test`, `basics64-test`, `boot64-test`, `aarch64-test`; `lldb64-test` and `aarch64-lldb-test` (lldb-1); `libc64-test` (waitpid-events-2); `riscv64-test` (bug 4's `_start`).

## Merged forward (2026-12-12)

`night-b2` was moved: its FP self-test fix (TheKernel 7a6f2cb), then `main` merged in, with batches 1 and 3 and the test disks' sizes worked out (TheKernel d239df3, TheTaaJ bb57b828). This batch was built on the old `night-b2`, so `night-b6`, already merged forward, was merged into it, in both repositories (a fast-forward push, nothing forced). K263's row in era-25.md, changed on both sides, was merged by its words; this batch's own disks (64 MiB, made by its tests) are not the test disk.

## The first full test (2026-12-12, 23:14): what was the batch's own

1. **`lldb64-test` and `aarch64-lldb-test`: "bt did not show libc's start under main".**
   - Evidence: lldb's `bt` has `main`, `c::begin`, `__taaj_c_start`, `_start` on x86-64, and `main`, `c::begin` on AArch64. Nothing past `_start`.
   - Cause: the check wanted `__taaj_c_start` as frame 2 and `_start` as frame 3. night-b2 gave libc's start a function of its own (`c::begin`, for its small frame), after lldb-1 was written.
   - Fix: `lldb-test.sh` takes either as frame 2, and `_start` as frame 3 or 4; the stack must still end at `_start`, with no frame after it.
   - Proof: the new checks on both machines' saved output of that night pass; with a frame at 0xc put after `_start` they fail, as they should. Not yet booted again.
2. **`cmake64`: "mv: cannot stat cmake-4.2.3.tar.gz.part".**
   - Evidence: `cmake64` and `cmake-aarch64` both said "downloading" in the same second.
   - Cause: `make -j` runs `build-cmake.sh` for both CPUs at once, and they share the download, the source tree, the host's ninja and the configuration.
   - Fix: the shared steps under a lock (`flock`) beside the tarball. `build-python.sh` and `build-git.sh` share only their download, the same way: locked too.
3. **`cmake-aarch64`: "Cannot find appropriate Ninja processor on this system".**
   - Evidence: `cmake_bootstrap.log` has "Try: /usr/bin/make".
   - Cause: `make test64` passes `MAKE=/usr/bin/make` in the environment, and CMake's bootstrap takes `MAKE` over the ninja it finds on PATH. Built alone by hand, without `MAKE` there, it worked.
   - Fix: `build-cmake.sh` gives the bootstrap `MAKE` as its own ninja.
   - Proof: the bootstrap alone, with `MAKE=/usr/bin/make`: the same error (exit 8); with the ninja: exit 0 and a `build.ninja`.

The others that failed in that try (`aarch64-libmake-test`, `aarch64-mnt-test`, `screen64-test`, `aarch64-ninja-test`, `kill64-test`, `basics64-test`) are selftest panics and unanswered services, most with "CPU 0 had no tick" beside them; the PC was short of memory (another program on it held 12 GB). Their retry says whether any is the batch's.

---

## 521 · The terminal speaks xterm: control codes, colours, the history (term-1)

[The entry](journal/521-term-1.md)

- `cargo test` in `console/` (the grid, its sequences, its history) and in `gui/` (the screen reader).
- gui64-test and aarch64-gui-test say "the terminal's red cells (K269): N pixels in colour, 0 in high contrast".
- On TheTaaJ, in the terminal: `printf "\033[1;31mred\033[0m\n"`. Scroll back with Shift+Page Up or the wheel.
- `docs/terminal.md` is the list of what the terminal understands.

---

## 522 · A prompt of one's own, and a shell in colour (shell-5)

[The entry](journal/522-shell-5.md)

- `cargo test` in `lineedit/` (the prompt's escapes, the colours through the terminal's grid).
- On TheTaaJ, in `/.shrc`:

```
PS1='\e[1;32m\u@\h\e[0m:\e[1;34m\w\e[0m (\?)\$ '
HIGHLIGHT=1
SUGGEST=1
lc() { ls --color "$@"; }
```

---

## 523 · The terminal zooms, finds and follows links (term-2)

[The entry](journal/523-term-2.md)

- On TheTaaJ, in the terminal: Ctrl+= and Ctrl+- zoom, Ctrl+0 back. Ctrl+Shift+F, type a word that scrolled away, Enter for the next one back, Escape. `echo /bin` then Ctrl+click `/bin`: the file manager opens on it.
- gui64-test's log says "[term] window 1: zoom: DejaVu Sans Mono 20 pixels per em, cells 12x25" and "[term] found \"printf\"".
- `cargo test` in `console/` and `gui/`.

---

## 524 · The terminal's tabs, panes and mouse (term-3)

[The entry](journal/524-term-3.md)

- On TheTaaJ, in the terminal: Ctrl+Shift+T, Ctrl+Shift+D, Ctrl+Page Up/Down, click a pane, `exit`. Double-click a word: it is on the clipboard (Ctrl+Shift+V).
- `printf "\033[?1000h"; stty raw 2`, then click: the report's bytes. `printf "\033[?1000l"` to stop.
- gui64-test's log: "[term] window 1: pane 1 opened ... in tab 2 of 2", "[term] a mouse report for the program: press of button 0".

---

## 525 · The terminal follows the theme, keeps every pane through a crash, and splits again (term-4)

[The entry](journal/525-term-4.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- **`cargo test` in `gui/`**, the new tests:
  - splits either way, closing up, renumbering, every pixel one pane's;
  - the tabs' shapes as bytes: torn, made-up and too-deep shapes come back as nothing;
  - high contrast wins over the theme, and each palette is readable;
  - a crashed terminal's tabs come back as their panes do.
- **boot64-test** (the terminal's crash, `TERMINAL_KEYS`, now with a tab open):
  - "echo kept in a tab" typed in the tab;
  - after the crash, `1 more panes were kept through the crash`, then `pane 1 put back, its text kept (N bytes)`;
  - Ctrl+Shift+W closes it, and the shell's `stty size` is the whole window's again.
- **gui64-test and aarch64-gui-test:**
  - Ctrl+Shift+E below pane 2, checked from the log to be as wide and about half as tall;
  - `exit` in each half;
  - `display theme light`: at least 100000 pixels of the light background in the picture, and fewer than 1000 in the dark one; then `display theme dark`.
- **aarch64-test.**

---

## 526 · `exit` closes a pane whose shell opened other panes (term-5)

[The entry](journal/526-term-5.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `make iso64` builds clean for x86_64.
- **Boot tests: for the night** (the user's rule: tests run at night). These were queued and then cancelled before they got the lock:
  - `gui64-test` and `aarch64-gui-test`: the new `exit` in pane 1, then Ctrl+Shift+W;
  - `boot64-test`: `start` is on every program's path;
  - `aarch64-test`.
- The fix is in the evidence's terms: term-4's run 3 shows shell 73 exiting while its pane stays open. With 74 holding its own screen as standard error, nothing of 73's screen is left open.

---

## 527 · The gui test waits for what comes after its keys, not for what came before (focus-check-1)

[The entry](journal/527-focus-check-1.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- The cause was read from the code (`qemu-boot.sh`'s and `qmp-type.py`'s `see:`) and from the logs: term-4's `build/aarch64/gui.log`, desktop-3's journal bug 2 and gl-2's journal.
- `bash -n` on qemu-boot.sh and gui-test.sh, and `py_compile` on qmp-type.py: clean.
- `next:`'s look past an offset, checked by hand: `tail -c +$((mark + 1))` on a file that holds the text only before `mark` finds nothing; text appended after it is found.
- **Boot tests: for the night** (the user's rule: tests run at night):
  - `gui64-test` 5 times and `aarch64-gui-test` 5 times, on this branch's top;
  - `edit64-test` and `aarch64-edit-test` once each (edit-test's three waits);
  - `boot64-test` and `aarch64-test` once each (the Makefile's `TERMINAL_KEYS`, `serial-type.py`, `typed_line.py`);
  - every run must pass. Any `qmp-type: never saw ... after the last key` or `qemu-boot: never saw ... after the last key` line in the logs is a wait that timed out, and is to be looked at even when the run passes.

---

## 528 · Completion beyond names, and sh-1's language at the keyboard (shell-6)

[The entry](journal/528-shell-6.md)

- At the prompt: `service ` Tab Tab; `service status ` then a letter and Tab; `ls -` Tab; `cd ` Tab (directories only); `echo $` Tab Tab.
- `echo '1 red green' > /etc/complete/mine` (with the directory `/etc/complete` made first), then `mine ` Tab Tab offers red and green.
- `set -o pipefail; false | true; echo $?` prints 1; without pipefail it prints 0.
- In a second terminal: `trap 'notify bye' EXIT`, then `exit` shows the notification.

---

## 529 · `trap` at the keyboard on the kernel's signals (shell-7)

[The entry](journal/529-shell-7.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo build --release` of the shell for x86_64 and for AArch64 (`aarch64-unknown-none-softfloat`): the entry assembles for both.
- **Boot tests: for the night** (the user's rule, 2026-12-10: develop by day, test at night): **boot64-test and aarch64-test**, with new lines in `SH1_KEYS` and `EXPECT_SH1`:
  - `trap 'echo got term' TERM; kill -TERM $$; true` prints `got term`;
  - `trap 'echo got hup' HUP; kill -s HUP $$; true` prints `got hup`;
  - `trap 'echo got chld' CHLD; wc welcome &`, then `wait; true`, prints `got chld`;
  - `trap - TERM HUP CHLD` puts them back.

---

## 530 · Init stops with SIGTERM before SIGKILL; a closed terminal is a hang-up (stop-1)

[The entry](journal/530-stop-1.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- The proposed `stop after` parser was written and host-tested in `servicefile` (its 11 tests pass, with new cases: 0, 10 and the default read, 31 and `soon` refused), then taken out of this branch: the diff is in the mailbox proposal.
- `cargo build --release` of `shell`, `term` and `init`, for x86_64 and AArch64: clean.
- **Boot tests: for the night** (the user's rule):
  - **`power64-test`:** pc-off sets `trap 'write termsaved on-term; exit' TERM`, then `poweroff`. It checks `[init] shell ended on SIGTERM, in N ms`, and that `termsaved` holds `on-term` on the disk afterwards (`tfstool get`). Its other checks (the disk shut down before blk is stopped, the services stopped in order) see whether the graces changed anything.
  - **`gui64-test` and `aarch64-gui-test`:** in tab 2's last pane, `trap 'notify hup in the pane' HUP` and `forever`, then Ctrl+Shift+W. They check `the terminal is gone: SIGHUP to the foreground job (1 programs)`, `a hang-up: HUP's trap ran`, and the notification `hup in the pane`.
  - **`boot64-test` and `aarch64-test`:** `service stop dev` (EXPECT_SERVICE) now goes through SIGTERM; dev does not catch it and ends at once.
  - **`kill64-test`, `stall64-test`, `nvme64-test`, `ahci64-test`, `usb64-test`, `net64-test`:** their watchdog restarts (`ended with code -1001`) must be unchanged.
- `stop after SECONDS` (added afterwards): `servicefile`'s host tests, 11 pass; `init` builds for x86_64.

---

## 531 · The terminal answers reports, and has the application modes (term-6)

[The entry](journal/531-term-6.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `console`'s host tests: 34 pass, among them the new `reports_and_modes_of_term_6`. It checks:
  - each report's answer and their order;
  - that other numbers are not answered;
  - multi-digit positions;
  - a hundred `CSI 6 n` in a row: whole answers only, never over 128 bytes;
  - every new mode set, reset and ended by `ESC c`;
  - 1003 against 1000;
  - `Report::Motion` given only under 1003.
- `gui`'s host tests: 152 pass.
- `term` builds for x86_64 and AArch64 (`cargo build --release`, both targets). No full `make iso64` in this tree: by day no boot, and the night run builds it.
- `kernel64/scripts/gui-test.sh` (TheKernel), after the mouse-report steps:
  - `printf "\033[5n"; stty raw 1`: the terminal must log `answered a report (4 bytes)`, and the shell's raw read must print `raw: 1b 5b 30 6e`;
  - `printf "\033[?1h"; stty raw 1`, then Up: the raw read must print `raw: 1b 4f 41`.
- **Boot tests: for the night** (the user's rule: no boot tests by day):
  - `gui64-test` and `aarch64-gui-test`: the new steps and checks above, and the rest of the terminal's checks unchanged;
  - `edit-test`: the editor runs in the terminal and uses its keys.

---

## 532 · At the session's end, SIGTERM reaches what the shell started (stop-2)

[The entry](journal/532-stop-2.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `shell` builds for x86_64 and AArch64 (`cargo build --release`).
- **Boot tests: for the night** (the user's rule: no boot tests by day):
  - `power-test` (x86_64):
    - pc-off now also starts `forever sleep &`, and checks `the session ends: SIGTERM to 1 programs it started, 0 still running ...` and `"forever" ended by signal 15 (SIGTERM)`;
    - pc-button checks the untrapped idle path (two lines above);
  - `gui64-test` and `aarch64-gui-test`: stop-1's hang-up checks and the panes' `exit`, on the changed `attend`;
  - `boot64-test`: jobs, `wait`, Ctrl+C, `read`;
  - `aarch64-test`.

---

## 533 · 24-bit colour, exact (term-7)

[The entry](journal/533-term-7.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `console`'s host tests: 35 pass. Among them is the new `twenty_four_bit_colours_of_term_7`:
  - exact colours, foreground and background;
  - the same colour takes one slot;
  - a cube colour takes none;
  - 40,000 distinct colours over many screens: every cell on the screen is exact at the end, the oldest history line is close (one of 16-255), the newest is exact;
  - `reset` frees every slot, and another layout is not adopted;
  - the generation changes when slots are freed;
  - any bits in the slots are read without a panic.
- `gui`'s host tests: 152 pass. `lineedit`'s: 27 pass.
- `term` builds for x86_64 and AArch64.
- **Boot tests: for the night** (the user's rule):
  - `gui64-test` and `aarch64-gui-test`: the terminal's drawing, colours and kept-text checks after a restart (now in layout 2);
  - `edit-test`: the editor's colours.

---

## 534 · The keys move between panes by the keyboard (term-9)

[The entry](journal/534-term-9.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `gui`'s host tests: 153 pass. The new `the_keys_move_to_the_pane_that_way` builds a tab split three ways:
  - left; on the right, top above a bottom that is split again;
  - each direction from each pane, the edges, a pane not shown, and a single pane.
- `term` builds for x86_64.
- `kernel64/scripts/gui-test.sh` (TheKernel), after pane 3's `exit`, in tab 2's two panes:
  - `ctrl-shift-right` must give pane 2 the keys;
  - `ctrl-shift-left` must give them back to pane 1;
  - a second `ctrl-shift-left` at the window's edge must log nothing more. It is checked as exactly one `pane 1 has the keys (Left)` line.
- **Boot tests: for the night:** `gui64-test` and `aarch64-gui-test`.

---

## 535 · Every match of the search highlighted (term-10)

[The entry](journal/535-term-10.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `console`'s host tests: 36 pass. The new `every_match_on_a_line_term_10` checks any case, overlapping matches, a line with none, a line past the end, and an empty query.
- `term` builds for x86_64 and AArch64.
- `kernel64/scripts/gui-test.sh`: the existing find of "printf" must now log `, N in sight` with N at least 1.
- **Boot tests: for the night:** `gui64-test` and `aarch64-gui-test`. The search's screendump would show the highlighting; the check reads the log.

---

## 536 · `$VARIABLES` in PS1 (shell-8)

[The entry](journal/536-shell-8.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `lineedit`'s host tests: 28 pass. The new `a_prompt_s_variables_expanded_once` checks the word with the host's own POSIX `sh`, as an independent judge of the quoting:
  - a directory holding `$(echo ran)`, `` `echo ran` ``, `\$X` and `"` is printed as it is;
  - the template's `$X`, `${Y-none}`, `$(echo cmd)` and `$((1+2))` are expanded, and `\$`, `\?` and `"q"` come out right;
  - `X` holding `$(echo ran)` is shown, not run;
  - colours and escapes are as before;
  - with nothing to expand, the result is the same as `expand_prompt`'s.
- `shell` builds for x86_64 and AArch64.
- **Boot tests: for the night:** `boot64-test` and `aarch64-test`. `LANGUAGE_KEYS` now types:
  - `PS1='[$x:$((2+3))]> '`, which must log the prompt `[inner:5]> ` (`x` is the language test's `$(echo inner)`);
  - `x='$(echo no)'`, which must log `[$(echo no):5]> `, not run;
  - `unset PS1`.
  These are two new `EXPECT_LANGUAGE` patterns.

---

## 537 · desktop-10: window shadows (K231)

[The entry](journal/537-desktop-10.md)

- **Host:**
  - `cd gui && cargo test`: 151 + 4 passed, including the updated damage tests: opening damages `outer()` (100, 50, 210 x 132 for a 200 x 100 window); a drag damages the old and the new place with their shadows; a click damages the raised window's `outer()`; closing damages the closed one's frame and shadow.
  - `make user64 user-aarch64`: built, no warnings.
  - `make unsafe-check`: passed.
- **For the night:**
  - `gui64-test`, `aarch64-gui-test` and the other tests that take a picture of the screen: `screen-test`, `deskbench-test`, `edit-test`, `languages-test`.
  - **`gui-test`'s two desktop pixels**, checked by exact colour (320,228 "where counter was" and 100,90 "where the terminal was"), are now guarded rather than left to chance (TheKernel `f5ae4d9`).
    - **Why they are clear:** a shadow falls only right of and below its frame. At the picture the only window is the terminal, last moved to (519, 330), so both points lie left of every frame and shadow.
    - **The guard:** before the colours are checked, the test reads the log up to the display's crash and requires that every other window has closed, and that the terminal's last place keeps both points left of or above it. Otherwise it fails saying so, not with a colour that is wrong for another reason.
    - **Proof:** the guard passes on two earlier `gui64` logs (TheTaaJ-night, TheTaaJ-sched). It refuses each log changed in one way: with window 5 never closed, and with the terminal moved to (90, 80).
  - The pointer check is safe: the arrow is drawn last, in exact colours, and shadows only darken, so they make no stray white.

---

## 538 · desktop-11: pointer moves for windows that ask (any-motion, hover)

[The entry](journal/538-desktop-11.md)

- **Host:**
  - `cd gui && cargo test`: 153 + 4 passed. New tests:
    - `moves_with_no_button_go_only_to_windows_that_asked` (the desktop): nobody asked, then asked, frame and other window and desktop, the grab's press-drag-release through `deliver`, a button held from outside, the open menu, turned off;
    - `a_window_that_asked_is_sent_moves_with_no_button` (the manager);
    - the kept state holding `motion` beside `minimised`;
    - `Motion` and `Hover` in the round trips of every report and decision;
    - `Request::Motion` encoded and decoded, 2 and an empty one refused.
  - `cd protocols && cargo test`: 41 passed, including the cross test with `Motion`.
  - `make idl-check`: passed.
  - `make user64 user-aarch64` (no warnings) and `make unsafe-check`: passed.
- **For the night:** `gui64-test` and `aarch64-gui-test` (the pointer, the grab, the wm's crash and the display's restart), and Track B's terminal tests once `term` asks for motion. No boot test yet sends `Motion`. The first one should come with term's side: `printf '\e[?1003h'` in a pane, then a mouse move with no button, checking the program reads a motion report.

---

## 539 · Hover moves for 1003, and links under the pointer (term-8)

[The entry](journal/539-term-8.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `gui`'s host tests: 166 pass (with desktop-11's). `console`'s: 36 pass.
- With `RUSTC_BOOTSTRAP=1`, as the Makefile builds them: all user programs for x86_64; `term`, `display` and `wm` for AArch64.
- `idl check`: the protocols are what `idl/` says.
- `gui-test.sh`: `printf "\033[?1003h"; stty raw 1` must log `every move of the pointer asked for`; a pointer move with no button must reach the shell as `raw: 1b 5b 4d 43`; `printf "\033[?1003l"` must log `no longer asked for`.
- **Boot tests: for the night:** `gui64-test`, `aarch64-gui-test`, `boot64-test`, `aarch64-test`.

---

## 540 · A split's halves resized, by keys and by dragging (term-11)

[The entry](journal/540-term-11.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `gui`'s host tests: 169 pass. Three are new:
  - `a_splits_line_moves_and_every_pane_keeps_its_least`:
    - `split_of` for a pane in each half and either way;
    - a quarter share;
    - drags past both ends, kept to 8 columns (`pane` gives exactly `PANE_COLUMNS_MIN`) with nothing lost to rounding;
    - a stored 99% held to two rows;
    - nested splits leaving room for both inner panes;
    - a part too small to move in;
    - a split that does not exist.
  - `a_moved_split_is_kept_as_bytes_and_an_even_one_as_before`: the old form unchanged, the new form read back, and shares of 0 and 100 and a missing share refused.
  - `a_line_is_grabbed_near_it`.
- `term` builds for x86_64 and AArch64.
- `kernel64/scripts/gui-test.sh` (TheKernel), after term-9's steps, in tab 2 (pane 1 beside pane 2):
  - `alt-shift-right` and `alt-shift-left` must each log `split 0 moved to` once;
  - Left must put the line back at the even split's size;
  - `alt-shift-up` finds no line across pane 1 and must log nothing (the count is exactly 2).
- **Boot tests: for the night:** `gui64-test` and `aarch64-gui-test`.

---

## 541 · Tab says what options do; subcommands have their own arguments (shell-9)

[The entry](journal/541-shell-9.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `lineedit`'s host tests: 31 pass. Three are new:
  - `subcommands_have_their_own_arguments_and_options_say_what_they_do`:
    - `pkg add` gives files and `pkg remove` gives services (in the test's description);
    - a word that is not a subcommand keeps the program's rules;
    - a subcommand's option is offered after it only;
    - notes are sorted and given only for options that match;
    - lines that said nothing before still say nothing;
    - at most 64 subcommands.
  - `tab_lists_options_with_what_they_do` (the editor, on a 40-column screen):
    - the notes line up;
    - a long note is cut at the edge, and no row passes 40 columns;
    - a word without a note stands alone;
    - with no notes, the list is rows as before;
    - an escape in a note never reaches the screen.
  - `the_ported_programs_descriptions_read`: every line of the five files is read, and every option has a note.
- `shell` builds for x86_64 and AArch64. `make -n run-disk` puts the five files.
- Boot keys (`SH1_KEYS`, in `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`): `wc -` with Tab twice must log `Tab listed 3 names, 3 with what they do: -c -l -w`, and the screen must show the row `-c  bytes`.
- **Boot tests: for the night:** `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`.

---

## 542 · The highlighting reads quotes (shell-10)

[The entry](journal/542-shell-10.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `lineedit`'s host tests: 33 pass. Two are new, read through `console::Grid`, the terminal's own parser:
  - `quotes_are_read_as_the_language_reads_them`:
    - quoted names (`'ls'`, `e"ch"o`) green;
    - strings yellow;
    - `'x;y'` one string;
    - a quoted `if` red, with the word after it plain;
    - `$cmd`, `"$c"` and `` `w` `` plain;
    - an open quote's mark magenta, in an argument and in a command's name;
    - `\;` not an operator;
    - `X="a b" ls`;
    - `'X=1' ls`;
    - a comment.
  - `a_closed_string_is_sent_whole_in_its_colour`: typed key by key, the closing quote redraws the string from its opening quote as `ESC[33m'a b'`. This is what the boot test looks for.
- The shell builds for x86_64 (only `lineedit` changed).
- Boot keys (`SH1_KEYS`, at their end, in `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`):
  - `HIGHLIGHT=1`, then `echo 'q q' hl`, then `unset HIGHLIGHT`;
  - the log must hold `33m'q q'`.
- **Boot tests: for the night:** `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`.

---

## 543 · Tab inside quotes, and names put in inert (shell-11)

[The entry](journal/543-shell-11.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `lineedit`'s host tests: 36 pass. Three are new:
  - `a_name_tab_puts_in_is_inert_whatever_it_holds`:
    - twelve names: `$(rm x)`, `a'b`, `a"b`, `` `touch y` ``, `a;touch z`, `a b`, `*`, `a\b`, `#c`, `~d`, `x=1` and `a&b|c>d`;
    - each completed after nothing, after `'`, after `"`, and after its first character typed by hand (when that is a letter);
    - each line read by the host's `sh` (`printf '%s|'`, the environment cleared, in an empty directory) must give the name whole, and the directory must stay empty;
    - also: `'x` → `'x'\''y'`, `"a` with `$`, backquote, `"` and `\` escaped, a plain name as before, `'my fi` → `'my file' `, a common part put in closed and the next Tab going on, `"$HO` → `"$HOME" `, `${P` → `${PS1} `.
  - `a_name_with_a_control_character_is_never_completed`: names with a newline or an escape are not put in and not listed. With another name beside them, that one is completed.
  - `the_context_reads_quotes`: quoted blanks, `;` and `<`; a quoted program's name; `$` in "..." and in '...'.
- The shell builds for x86_64.
- **Boot tests: for the night:** `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`. They type Tab after `service st`, `$tabv` and `wc -`, and their results must be as before. No new boot keys: a file with a special name on the test disk would need a disk change for one check, and the rule is the host's `sh`'s, tested here.

---

## 544 · The keypad's Enter and slash in the application's form (term-12)

[The entry](journal/544-term-12.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `input`'s host tests: the new `the_keypads_enter_and_slash_have_codes_of_their_own` passes, and so do the 93 others.
- `term` builds for x86_64.
- `kernel64/scripts/gui-test.sh` (TheKernel), after term-6's `ESC O A` step: `printf "\033="; stty raw 1`, then `kp_enter`. The shell's raw read must log `raw: 1b 4f 4d`. Then `printf "\033>"` puts the keypad back.
- **Boot tests: for the night:** `gui64-test` and `aarch64-gui-test`.

---

## 545 · Syntax errors marked as the line is typed (shell-12)

[The entry](journal/545-shell-12.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `lineedit`'s host tests: 40 in the library (4 new) and 3 in the new `tests/with_sh.rs`. That file runs `first_error` with sh-1's own parser: `libc/src/sh.rs` read by `#[path]`, unchanged, as `make libc-test` builds it on its own. sh.rs's own 58 tests run there as well.
  - `the_word_where_it_goes_wrong` and `its_cost_is_bounded`, with a small made-up language: the word found, operators, bytes not characters; at most 12 verdicts for 400 words, 1 for a right line, 0 for one over `CHECK_MAX`.
  - `what_ends_too_soon`.
  - `a_syntax_error_is_shown_on_red_and_checked_once_a_line`, through `console::Grid`:
    - the second `|` of `ls | | wc` is on red, and the first is not;
    - moving the cursor asks the checker nothing;
    - mended, nothing is red.
  - `the_shells_own_errors_are_found_where_they_are`:
    - `echo a | | wc` gives the second `|`;
    - `echo a; fi; echo b` gives `fi`;
    - `ls )` gives `)`;
    - `echo >` gives `>`;
    - `if true` and `echo 'open` are unfinished, not errors;
    - nothing is run (the empty directory above).
  - `a_long_line_costs_little`: on a 2041-byte line wrong at its end, 11 parses, 4.5 ms in a release build and 34 ms in a debug build.
  - `what_the_boot_test_looks_for`: typed key by key, the second `|` is sent as `ESC[41m|`.
- The shell builds for x86_64.
- Boot keys (`SH1_KEYS`, with shell-10's `HIGHLIGHT=1`, in `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`): `echo a | | x` is typed, then dropped with Ctrl+U. The log must hold `41m|`.
- **Boot tests: for the night:** `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`.

---

## 546 · Installed packages, subcommands' notes, and /bin watched (shell-13)

[The entry](journal/546-shell-13.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `lineedit`'s host tests: 42 in the library (2 new) and 61 in `tests/with_sh.rs`:
  - `packages_and_words_notes`:
    - `pkg remove` offers the installed packages, as many as are typed;
    - `pkg ` lists the three subcommands with their notes, and only the words offered get notes;
    - a source that cannot know the packages offers nothing;
    - `WORD ::` with no text says nothing, and a later line wins.
  - `a_program_put_in_bin_while_typing_turns_its_name_green`:
    - with 2000 commands, a list without the typed name leaves it red, and one with it turns it green, the line otherwise as it was;
    - the same list again writes nothing;
    - measured: 285 µs (debug) and 145 µs (release) to take 2001 commands and redraw, paid only when `/bin` changed.
- The shell builds for x86_64.
- Boot keys (`SH1_KEYS`, with `HIGHLIGHT=1`, in `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`):
  - `write bin/hlnew x`, then a wait until the log says `[shell] /bin changed (N events): M commands known` (an EXPECT pattern too);
  - `rm bin/hlnew`, then `unset HIGHLIGHT`, which closes the watch;
  - one more `write`/`rm` in `/bin`, so that the file service drops the closed watch (the workaround, until mailbox 83's fix). The second `ps` must count the same channels as the first.
  - `bin/hlnew` is removed both times: the test leaves `/bin` as it found it.
- **Boot tests: for the night:** `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`.

---

## 547 · Why a line is wrong, shown before Enter (shell-14)

[The entry](journal/547-shell-14.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `lineedit`'s host tests: 43 in the library (1 new) and 62 in `tests/with_sh.rs` (1 new):
  - `why_the_line_is_wrong_is_greyed_after_it`:
    - `ls | |` shows `  syntax error: '|' where a command should be` after it, grey, with the cursor at the line's end;
    - Right takes nothing;
    - moving back hides it, and mending the line hides it;
    - on a 20-column grid it is cut to the row.
  - `the_reason_is_sh_s_own`: sh-1 says `syntax error: '|' where a command should be` for `echo a | | x`.
  - shell-12's tests updated for the reason after the line.
- The shell builds for x86_64.
- Boot expectations (`EXPECT_SH1`, in `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`): after shell-12's `echo a | | x`, the log must hold `syntax error: '|' where a command should be`. The line is dropped with Ctrl+U, not run, so that text can only be the hint's.
- **Boot tests: for the night:** `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`.

---

## 548 · The terminal's zoom kept for the next start (term-13)

[The entry](journal/548-term-13.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test` in `gui/`: 170 (1 new), `a_kept_zoom_is_read_whatever_the_file_holds`:
  - `bitmap`, 10, 13, 20, 48 kept;
  - 0, 9, 49 and a 23-digit number clamped;
  - eleven bad values refused (empty, blank, signs, units, hex, case, a fraction, an escape sequence, non-ASCII);
  - every face written reads back as itself;
  - every kept or clamped size makes a place of 1 to 160 x 1 to 60 cells.
- The write's whole-or-nothing rests on TaajFS's host tests, which are not changed here:
  - `a_rename_replaces_what_unix_lets_it` (a file over a file in one commit: "the name was never missing");
  - `a_power_cut_at_any_write_leaves_old_or_new_state` and `a_power_cut_during_a_move_leaves_it_in_one_place`.
  - settingsd's own sequence (write, check, rename, remove on failure) runs only on TheTaaJ, so it has no host test; tonight's gui-test checks it.
- term and settingsd build for x86_64 and AArch64.
- Boot checks added to `gui-test.sh` (TheKernel):
  - after Ctrl+=, `[settings] terminal.zoom=20`;
  - after Ctrl+0, `[settings] terminal.zoom=bitmap`;
  - no `[settings] could not write`.
- **Boot tests: for the night:** `gui64-test` and `aarch64-gui-test`. `boot64-test` too, which sets `time.zone` through the new `save`.

---

## 549 · The terminal's own bold and italic faces (term-14)

[The entry](journal/549-term-14.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test` in `gui/`: 173 (3 new):
  - `bold_and_italic_come_from_their_own_faces_once_loaded`:
    - drawn made-up first, with the face wanted and nothing read;
    - `load_styles` loads it: **0.3 ms for the bold face on the host** (a debug build, parse and reads of 4000 bytes at a time);
    - the H then differs from the made-up bold;
    - the oblique `l` leans;
    - no style face is ever a fallback.
  - `a_style_face_missing_or_damaged_leaves_the_made_up_style`: six cases, each still drawing exactly the made-up bold, logging, and not asked for again:
    - missing; empty;
    - cut to a third;
    - its table directory scrambled;
    - not a font;
    - another font (Thai, no `M`).
  - `without_files_no_style_face_is_wanted`.
- `put-fonts.sh` on a fresh 4096-block TaajFS image (host `tfstool`): 14 fonts and both licences; fsck clean; 1208 blocks used. The languages disk keeps room for its programs (2888 of 4096 free).
- term and edit build for x86_64 and AArch64.
- Boot checks added to `languages-test.sh` (TheKernel):
  - `printf` bold, bold italic and italic text beyond ASCII;
  - each of the three faces is loaded once from `/fonts`;
  - the terminal says how long the load took. The test prints the line, for the measure on TheTaaJ.
- **Boot tests: for the night:** `languages64-test` and `aarch64-languages-test`.

---

## 550 · The terminal's tabs and panes kept for the next start (term-15)

[The entry](journal/550-term-15.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test` in `gui/`: 174 (1 new), `a_kept_layout_is_read_whatever_the_file_holds`:
  - a split with moved shares, plus a second tab, written and read back as it was;
  - one pane;
  - `1:5000,5001` and `1:5000,4250015002` pinned (what gui-test looks for and puts on the disk);
  - too long for a setting: not kept;
  - fewer panes allowed than it names: refused;
  - 16 bad values refused (empty, no tab shown, a negative or huge number, odd or non-hex, a lone pane 1, an escape sequence, a NUL);
  - 2304 generated byte strings: each taken or refused without a panic, and whatever is taken names its panes once each.
- term builds for x86_64 and AArch64.
- Boot check added to `gui-test.sh` (TheKernel): after Ctrl+Shift+T, the log has `[settings] terminal.layout=1:5000,5001`.
- **The layout put back: a third boot of gui64-test on the same disk** (x86_64, as its second; the pattern of Track C's `lid-setting-1` in thermal-test). Before it, from the host (`tfstool`):
  - `/etc/settings` must hold the first boot's last layout, `terminal.layout=0:5000`. The terminal ends with one pane, so this is its own write, whole on the disk;
  - no `/etc/settings.new` is left behind (term-13's write);
  - the value is then made `1:5000,4250015002`: two tabs, the second panes 1 and 2 side by side, shown. The host test pins that text.
- The third boot must then:
  - say `the layout kept in the settings has 3 panes in 2 tabs` and `the kept layout put back: 3 panes in 2 tabs`;
  - run `echo restored` in a restored pane's shell;
  - refuse nothing;
  - leave the value unchanged on the disk.
- **Boot tests: for the night:** `gui64-test` (three boots) and `aarch64-gui-test`.

---

## 551 · The root watched too, for programs put there (shell-15)

[The entry](journal/551-shell-15.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test` in `lineedit/`: 44 in the library (1 new) and 62 in `with_sh.rs`. The new one is `only_names_coming_or_going_change_the_commands`:
  - made, renamed (also from a hidden name to a shown one) and lost events count;
  - bytes changed, `.sh_history`, hidden to hidden, and the directory itself do not.
- The shell builds for x86_64 and AArch64.
- Boot keys (`SH1_KEYS`, in `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`), after shell-13's:
  - `write hlroot x`; the log must say `[shell] the root changed (N events): M commands known`;
  - `rm hlroot`;
  - after `unset HIGHLIGHT`, the workaround's `write hlroot x; rm hlroot` too.
- **Boot tests: for the night:** `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`.

---

## 552 · The voice's settings: rate, pitch and volume (voice-1)

[The entry](journal/552-voice-1.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test --release` in `speech/`: 19 (2 new):
  - `the_voice_takes_its_settings_whatever_they_hold`: kept, trimmed, clamped (1000, a 23-digit number, 1); seven bad values refused and changing nothing (a sign, a word, a fraction, hex, `+3`, an escape sequence, Arabic-Indic digits); unknown names ignored; empty is the default again; the defaults within their ranges.
  - `the_voice_cannot_be_set_silent`: volume 0 is clamped to 20, and "Hello world" at the floor peaks at 5241 against 20969 at the default (more than an eighth, and over 1000).
- `say`, `term` (whose voice it is) and `display` build for x86_64, and say and term for AArch64.
- Boot check added to `speech-test.sh` (TheKernel). Before `display reader on`: `setting set speech.volume 1000` and `setting set speech.pitch fast`. The reader's voice, reading them as it starts, must log `speech.volume="1000" is past its range: 100` and `speech.pitch="fast" is not a whole number: left as it was`. Both keep the recording's measures true: louder, and the default pitch.
- **Boot tests: for the night:** `speech64-test`.

---

## 553 · Find and replace in the editor (edit-1)

[The entry](journal/553-edit-1.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test` in `gui/`: 177 (3 new) and the toolkit lock's 4:
  - `replace_asks_at_each_match_and_all_replaces_the_rest`: the dialogs' order; Enter replaces and selects the next; `a` replaces the other two ("replaced 2"); Ctrl+Z undoes all of them at once, then the first; Escape stops with nothing changed; an empty replacement takes the match out; "nothing more to replace".
  - `a_replacement_holding_what_it_replaces_ends`: "a" with "aa" over `a b a\naa` gives `aa b aa\naaaa` (4) and ends; one at a time it asks once more at most; an empty search is refused and nothing is asked.
  - `replace_matches_within_lines_and_whole_clusters`: no match across a line's end; 日本 → にほん, ú → u; `e` is not found in `cafe\u{301}` but is in `fe`; `e\u{301}` → é; find skips the e of a combining é.
- `edit` builds for x86_64 and AArch64.
- Boot check added to `edit-test.sh` (TheKernel), in window 5 after the menu's go to line (line 2): Ctrl+R, `line`, `LINE`, then Enter at the match. It checks `asked in a dialog: replace this one`, `replace: This` and `nothing more to replace`, and that utf8 on the disk has `second LINE`. The byte count is the same (65).
- **Boot tests: for the night:** `edit64-test` (x86_64 and AArch64).

---

## 554 · Smart case in the editor's find and replace (edit-2)

[The entry](journal/554-edit-2.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test` in `gui/`: 178 (1 new), and the toolkit lock's 4. `smart_case_lowercase_finds_any_case_a_capital_exactly`:
  - "taaj" replaces all three of TaaJ/taaj/TAAJ, and "TaaJ" replaces only itself;
  - Cyrillic and Greek in any case, through replace-all and one at a time;
  - "ß" finds ẞ;
  - "i" replaced with I over `İzmir` leaves the İ;
  - **a replace over `İ1 ẞ2 i\u{307}3 ß4`**: ß→ss (both), i+U+0307→I (not the İ), 1→- (the İ before it whole), s2→nothing. The text after each is exact, with no letter cut;
  - find in lower case finds WORD, but still not the e of an e+U+0301.
- `edit` builds for x86_64.
- Boot check added to `edit-test.sh` (TheKernel): after edit-1's replace puts in LINE, Ctrl+F `line` must log `found: cursor at line 2, column 32`. That match exists only through smart case.
- **Boot tests: for the night:** `edit64-test` (x86_64 and AArch64).

---

## 555 · The editor opened at a place, and Ctrl+click on `file:line` (edit-3)

[The entry](journal/555-edit-3.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test` in `gui/`: 180 (2 new), and the toolkit lock's 4:
  - `places_after_names_and_going_to_them`: `/src/main.rs:12:5`, `notes:7`, `a:b:3` (a colon in the name), `a:x:3:4`. Eight non-places (`notes:`, `:12`, `a:1x`, a sign, a space, Arabic-Indic digits...). A 23-digit line is usize::MAX. `+12`, `+12:5`, and seven bad `+` forms. go_to_place clamps to the last line's end, takes 0 as 1, and moves from an accent back to its e.
  - `a_clicked_path_opens_with_its_place_as_separate_arguments`:
    - a file, a file with `:12:5` and `:12`;
    - a file whose own name ends in `:3` (itself);
    - a picture and a directory with a place (opened without it);
    - a missing one, with the lookup's error;
    - **`/x;rm -rf $(echo y)`, alone and with `:2`: one argument, exactly that text**;
    - `/a;b` missing;
    - **five control characters (a newline, before or after the place, ESC, CR, U+0085): refused, with a lookup that panics if called**;
    - **nine paths not starting with '/' (`-x:3`, `-x`, `--help`, `+3`, `+3:1`, `./a.c:3`, `a.c:3`, empty, `~/a`): refused, not looked up**; every argument before the path is `+` and digits; link_at finds no path in `-x:3` or `./a.c:3`;
    - link_at keeps `/src/a.rs:12:5` in `error at /src/a.rs:12:5: no`.
- `edit` and `shell` build for x86_64 and AArch64.
- Boot check added to `edit-test.sh` (TheKernel): after `cat utf8`, `edit +2:3 utf8` must log `opened at line 2, column 3`, and `edit utf8:9` must log `opened at line 3, column 1` (clamped). edit now ends cleanly six times, not four.
- **Boot tests: for the night:** `edit64-test` (x86_64 and AArch64). No boot test Ctrl+clicks a path yet (K274's never did); the decision is host-tested.

---

## 556 · Bracketed paste at the shell's prompt (term-16)

[The entry](journal/556-term-16.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test` in `input/`: 96 (2 new):
  - `a_paste_cannot_end_its_own_brackets`: `safe ESC[201~ \n rm -rf x ESC[200~` pasted gives no ESC at all, just `safe[201~\nrm -rf x[200~`. MODE_PASTE counts only outside the canonical mode.
  - `a_bracketed_paste_keeps_its_marks_in_order_and_always_ends`: as in Bugs 1. The cut paste ends with `ESC[202~` under MODE_PASTE and with `ESC[201~` without it (DECSET 2004's reader); the canonical mode has no marks, lines as before.
- `cargo test` in `lineedit/`: 47 (3 new) and 62 with sh:
  - `a_bracketed_paste_is_put_in_the_line_and_not_run`: `echo ` then a paste of `one\r\ntwo\tthree\n`. Nothing is run; the line is `echo one\ntwo\tthree\n`, shown `echo one↵two⇥three↵` with the cursor at cell 19. Backspace and Enter run `echo one\ntwo\tthree`, which is in the session's history but not in `to_save`. After it, Enter is Enter.
  - `a_cut_paste_is_said_and_needs_a_second_enter`:
    - `rm ` + a paste ended by `ESC[202~`: the note is on the screen and the line is drawn again under it; the first Enter runs nothing and says so; the second runs `rm /tmp/a-long-na`; the next line takes one Enter;
    - a paste of LINE_MAX + 50 bytes: the line is LINE_MAX, the note appears once, and two Enters are needed;
    - a whole paste takes one Enter; Ctrl+C drops the note.
  - `a_paste_cannot_act_as_keys`: Ctrl+U, Left, Alt+B and Ctrl+C inside a paste do nothing (`keep abcde`). A paste with no end is ended by Ctrl+C and the next `begin`. An end with no start is nothing.
- `shell`, `term` and `serial` build for x86_64, and shell and term for AArch64.
- Boot check added to `gui-test.sh` (TheKernel): the existing paste at the prompt (`echo ` + Ctrl+Shift+V, K41) must now log `[term] window 1: the paste bracketed`, which shows the shell's MODE_PASTE reached term. `[shell] line: "echo clicks: 2"` still holds.
- **Boot tests: for the night:** `gui64-test` (and `aarch64-gui-test`), `boot64-test` (the serial console takes the new bit).

---

## 557 · Titles and the clipboard from programs: OSC 0, 2 and 52 (term-17)

[The entry](journal/557-term-17.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test` in `console/`: 38 (2 new), the no-panic fuzz test among them (its state bound now includes the OSC states):
  - `titles_are_kept_cleaned_and_never_shown`:
    - BEL and ST endings, the string fed a byte at a time, and the screen still showing only the text around it;
    - `x\u{202E}gpj.exe` with isolates, RLM, U+0085 and a backspace becomes `xgpj.exey`;
    - invalid UTF-8, and every bidi control listed, taken out;
    - 5000 wide characters give a 64-character title;
    - CAN, OSC 1 and OSC 4 do nothing;
    - an ESC that is not ST drops the string.
  - `a_clipboard_request_is_kept_for_the_terminal_to_decide`:
    - `hello world`, and `newline\nrm -rf ~` as its exact bytes;
    - `?` is a Query;
    - seven bad base64 forms are Bad, and unpadded is taken;
    - a string past OSC_MAX, and one just past the decoded limit, are TooLong;
    - a request is dropped by a reset.
- `cargo test` in `gui/`: 181 (1 new) and the toolkit lock's 4. `the_clipboard_is_written_only_when_allowed_and_tabs_show_titles`:
  - only `allow` (trimmed) allows; none, empty, `yes`, `Allow`, `allow,always`, `1` and `deny` do not;
  - the labels with no title, split, a long title cut, a blank title, wide characters, and the width kept.
- `term` and `display` build for x86_64, and term for AArch64. term's const check that a grid fits in the kept memory passes.
- Boot check added to `gui-test.sh` (TheKernel), in the third, x86 boot (two tabs, so a bar). A file `osc` holds OSC 2 `osc` + U+202E + ` title` and OSC 52 `aGVsbG8=`. `cat osc` must log:
  - the title `"osc title"`, cleaned;
  - `asked to set the clipboard (5 bytes): refused`.

  Then `setting set terminal.clipboard-write allow` and `cat osc` again must log `set the clipboard: 5 bytes`.
- **Boot tests: for the night:** `gui64-test`.

---

## 558 · A new tab or pane starts where its shell was (shell-16)

[The entry](journal/558-shell-16.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `shell` builds for x86_64 and AArch64 (the taaj library with it). The parts are the existing `path::resolve` and `chdir`; nothing new is pure enough to host-test apart from them.
- Boot check added to `gui-test.sh` (TheKernel), in the tabs steps: tab two's shell runs `cd /bin`, then Ctrl+Shift+D splits it. The new pane's shell must log `[shell] started in /bin`. The steps after it run programs by name, which the directory does not change.
- **Boot tests: for the night:** `gui64-test` (the tab steps are in its first boot; `aarch64-gui-test` too, if it runs them).

---

## 559 · Indentation in the editor (edit-4)

[The entry](journal/559-edit-4.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test` in `gui/`: 183 (2 new), and the toolkit lock's 4:
  - `enter_keeps_the_indentation`:
    - four spaces kept, and a tab kept as a tab;
    - Enter inside the indentation keeps only what is before the cursor;
    - no indentation gives a plain new line;
    - one Ctrl+Z takes the line and its indentation back.
  - `tab_and_shift_tab_move_lines_a_stop`:
    - Tab over three lines, one of them empty: the empty one is left, and the selection moves;
    - one undo and one redo, with the cursor back where it was;
    - Shift+Tab over a tab, 2 spaces and 6 spaces (4 go), and its undo;
    - Shift+Tab with no selection works on the cursor's line, and records nothing on a line with nothing to take;
    - a selection ending at a line's start leaves that line be.
- `edit` builds for x86_64.
- Boot check added to `edit-test.sh` (TheKernel), in edit-3's `edit utf8:9` window: Ctrl+A, Tab and Shift+Tab must log `indented` and `outdented`, then two Ctrl+Q quit unsaved.
- **Boot tests: for the night:** `edit64-test` (x86_64 and AArch64).

---

## 560 · Home to the text, Backspace a stop (edit-5)

[The entry](journal/560-edit-5.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test` in `gui/`: 184 (1 new), and the toolkit lock's 4. `home_goes_to_the_text_then_the_start_and_backspace_takes_a_stop`:
  - Home on an indented line goes to the text, then the start, then back; Shift+Home selects to the text;
  - no indentation goes to the start; a tab counts as indentation;
  - Backspace takes 6 spaces to 4 and 4 to 0, and one undo puts a stop back;
  - after text, or after a tab, it takes one character.
- The existing tests that press Home on lines with no indentation pass unchanged. edit-test's lines have no indentation either, so its steps are unchanged.
- **Boot tests: for the night:** `edit64-test` (unchanged steps, run for the new keys' sake).

---

## 561 · The `history` command (shell-17)

[The entry](journal/561-shell-17.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test --lib` in `lineedit/`: 48 (1 new), `history_lists_numbers_finds_and_clears`. It checks:
  - the arguments: none, a number, a number too big (the whole history), `-c`, two words as one text, `--` before `-c` and before a number, an unknown option refused, a lone `-` as text;
  - the listing: four lines numbered 1-4, the pasted two-line entry shown as `a↵b`, the last 2, the last 0, those holding `c`;
  - an escape sequence and a C1 control shown as `?`;
  - after the clear: nothing listed, Up finds nothing, nothing left to save.
- `shell` built for x86_64 and AArch64, with no warnings.
- **A boot check, written now and run on the next test night:** `power-test.sh`'s pc-off machine (the one booted with a kept test disk) does four things first:
  - it writes `/.sh_history` holding `typed-by-mistake`, as an earlier session would have left it;
  - it types `history -c`;
  - then the existing steps run, ending in `poweroff`;
  - afterwards the script checks that the shell said `history: forgotten, and the file removed`, and that the `.sh_history` read from the disk holds neither `typed-by-mistake` nor `history -c`.

  The existing check that `write saved before-off` is in the history still holds: the line was typed after the clear. (`bash -n` passes; not booted tonight.)
- **Boot tests: for the night:** `power-test` (the new check above), `shell64-test`.

---

## 562 · The kept layout keeps each pane's directory (term-18)

[The entry](journal/562-term-18.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test --lib directory` in TheKernel's `abi/`: `a_pane_carries_a_directory_only_if_it_is_a_clean_absolute_path`. It checks:
  - a bare PANE, and one with a directory holding a space;
  - refused: a relative path, a newline, an escape sequence, a C1 control, bytes that are not UTF-8;
  - another mark is not a PANE;
  - exactly 240 bytes taken and 241 refused;
  - a Greek path taken.
- `cargo test` in `gui/`: 185 (1 new), `each_panes_directory_has_a_setting_of_its_own`. The name stays within 64 bytes, under `terminal.`.
- `make idl-check`: the generated code matches `idl/`, no released layout changed, and the C headers compile. `abi.lock` gains `display 1 Directory 25 path:bytes`.
- `term` and `shell` built for x86_64 and AArch64, with no warnings.
- **Boot checks, written now and run on the next test night:** in `gui-test.sh`:
  - **first boot:** after shell-16's `cd /bin` in tab two, settingsd must say `terminal.directory.1=/bin`;
  - **third boot:** the settings are given directories `/bin` and `/etc` for panes 1 and 2, and a stale pane 3 (`/nowhere`, outside the layout, not read).
    - The terminal must say "a new shell asked for each, 2 in the directory kept".
    - The shells must say "started in /bin" and "started in /etc".
    - No "directory asked for a new pane is not one".

  `bash -n` passes; not booted tonight.
- **Boot tests: for the night:** `gui-test` (above), `shell64-test`.

---

## 563 · Words for edit's keys (edit-6)

[The entry](journal/563-edit-6.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test` in `gui/`: 186 (1 new), and the toolkit lock's 4. `control_moves_and_deletes_by_words` checks:
  - **moves:** through `let x_1 = foo(bar);` stop by stop; past the end to the next line and back; a word selected with Shift;
  - **deletes:** Ctrl+Backspace twice and Ctrl+Delete once, then undone one by one;
  - **line ends:** Ctrl+Backspace at a line's start joins the lines;
  - **accents:** a decomposed `café` and a Greek word with a combining accent each move and delete as one word;
  - **Delete in spaces:** 6 → 2 → 0 spaces; from column 1, three to the stop; after text, one character.
- `edit` built for x86_64, with no warnings.
- **Boot tests: for the night:** `edit64-test`. Its steps are unchanged: they hold no Control with arrows or Backspace.

---

## 564 · One rule for words, in edit and at the shell's prompt (lineedit-words)

[The entry](journal/564-lineedit-words.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- **`script`:** `cargo test` 16 (2 new).
  - `words_are_runs_of_one_class_between_blanks`: every stop forward and back in `let x_1 = foo(bar);` and `cp /bin/old.txt  new`; blanks only; an empty line; places past the end.
  - `a_cluster_is_never_cut`: a decomposed `café`, a Greek word with an accent, a Devanagari conjunct with a vowel sign, a lone mark.
- **`lineedit`:** `cargo test` 49 (1 new, 1 rewritten), and `with_sh`'s 62.
  - `ctrl_and_alt_with_the_arrows_move_by_words`: the shared rule's stops through a path, with Ctrl and Alt.
  - `words_are_deleted_by_the_same_rule_as_edit`:
    - ESC DEL and ESC BS take `txt`, `.`, `my_file`;
    - Ctrl+W takes back to the blank;
    - Ctrl+Delete and Alt+D take forward;
    - an accent goes with its letter;
    - nothing happens at the ends.
- **`input`:** `cargo test` 97 (1 new). `terminal_bytes` sends ESC BS and ESC [ 3 ; 5 ~ / 3 ; 3 ~ with Ctrl or Alt, and the plain keys as before. `ctrl_w_and_ctrl_backspace_rub_out_a_word` checks the discipline; `é` is rubbed out whole and an empty line is left alone.
- **`gui`:** `cargo test` 186, edit-6's tests unchanged against the shared helper, and the decoder's new case.
- `shell`, `edit`, `term`, `kbd`, `hid`, `usbhid` built for x86_64, and `shell`, `edit`, `term` for AArch64, with no warnings.
- **Boot check, written now and run on the next test night:**
  - the Makefile's `EDIT_KEYS` types `echo wd xyz`, then Ctrl+Backspace, `k xyz q`, Ctrl+Left twice and Ctrl+Delete;
  - `EXPECT_EDIT` wants `wd k q`;
  - `typed_line.py` knows `ctrl-backspace` and `ctrl-delete`.
- **Boot tests: for the night:** the shell's edit-keys test (`EDIT_KEYS`), `edit64-test`, `gui-test`.

---

## 565 · Lines moved and copied with Alt (edit-7)

[The entry](journal/565-edit-7.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test` in `gui/`: 187 (1 new), and the toolkit lock's 4. `alt_moves_and_duplicates_lines` checks:
  - **one line:** moved down, to the end and no further; undo and redo, with the cursor;
  - **two selected lines:** moved up to the top and no further, the selection kept;
  - a selection ending at a line's start;
  - **copies:** with Down and with Up, one undo each; two selected lines copied with the copy selected;
  - **a one-line file:** moves do nothing and leave it unmodified.
- `edit` built for x86_64, with no warnings.
- **Boot tests: for the night:** `edit64-test` (its steps are unchanged; no Alt arrows).

---

## 566 · The text wrapped again when the terminal's width changes (term-19)

[The entry](journal/566-term-19.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test` in `console/`: 44 (6 new in `reflow::tests`, 2 rewritten):
  - **`narrowing_and_widening_keep_every_line_whole`:** 60 lines of 3-130 characters and a prompt, through 33, 7, 120, 12, 80, 79 and 81 columns. Every logical line is the same text each time, the cursor is still 8 cells into the prompt's line, and typing goes on there.
  - **`the_cursor_stays_on_its_character`:** the cursor on the second row of a wrapped line, through five sizes.
  - **`a_wide_character_never_parts_and_marks_stay`:** 中 and 文 at a 3-column edge, é with its combining accent kept, and joined again at 10.
  - **`a_selection_kept_by_spots_stays_on_its_characters`:** three points (on screen, in the history, below) found on the same characters after four resizes.
  - **`a_full_history_narrowed_to_one_column_is_bounded_and_whole`:** 1200 lines of 319 cells narrowed to one column, then widened. The history stays sound and within bounds, and the newest line comes back whole.
  - **`the_alternate_screen_is_cut_not_wrapped_and_erasing_ends_a_wrap`.**
  - **`cost::reflow_cost`** (ignored, run by hand): the times above.
- `gfx` 17, `gui` 187 + 4, `lineedit` 49 + 62, `speech` 19: unchanged.
- `term` built for x86_64 and AArch64, with no warnings.
- **Boot check, written now and run on the next test night:** `gui-test`'s second terminal, dragged to 39x15, must log `now 39x15, its text wrapped again`. `bash -n` passes.
- **Boot tests: for the night:** `gui-test`, `boot64-test`'s terminal.

---

## 567 · A kept layout's first pane starts in its directory too (term-20)

[The entry](journal/567-term-20.md)

- `cargo test` in `input/`: 98, `no_typing_or_paste_can_make_a_mark` new.
- `cargo test` in `kernel/abi`: `directory_tests`, with START_IN's four cases.
- `cargo test` in `lineedit/`: 49 + 62, as before.
- `shell` and `term` built for x86_64 and AArch64, with no warnings.
- **Boot check, written now and run on the next test night** (`gui-test`'s third boot):
  - `terminal.directory.0=/docs` is added to the kept settings;
  - the log must say `the first pane's shell told its kept directory` and `[shell] started in /docs, the terminal's kept directory`.
- Boot tests: for the night (`gui-test`, `boot64-test`).

---

## 568 · The main screen wrapped again after a full-screen program (term-21)

[The entry](journal/568-term-21.md)

- `cargo test` in `console/`: 45 (1 ignored, the cost measurement). New: `the_main_screen_is_wrapped_again_when_it_comes_back`:
  - the main screen at 20 columns with a 26-character line and a prompt;
  - the alternate screen shown, resized to 8x4 and to 11x6, written on;
  - back: every logical line whole, the long line wrapped at 11, the cursor after `$ `, and typing goes on there;
  - set aside again and widened to 40: joined again.
  - The test fails if `leave_alternate` only takes the new size (checked).
- `term` built for x86_64 and AArch64, with no warnings.
- **No boot test exercises it:** no program on the test disks uses the alternate screen. The host test is the proof. Boot tests: for the night (`gui-test`, unchanged behaviour otherwise).

---

## 569 · Programs may ask the terminal's colours (term-22)

[The entry](journal/569-term-22.md)

- `cargo test` in `console/`: 46 (1 ignored). New: `colours_asked_are_told_in_a_fixed_form_only`:
  - nothing answered before the terminal says its colours;
  - OSC 11 and 10, BEL- and ST-terminated, answered exactly;
  - OSC 4 with `001` and `9` answered as 1 and 9;
  - these get no answer: a set, `?;ESC[31mrm -rf /`, `?rm -rf /`, `?x`, an index `1x`, 256, an empty index, OSC 12;
  - six palette queries: every byte answered is of the fixed form;
  - a changed theme is answered as it is now.
- `term` built for x86_64 and AArch64, with no warnings.
- Boot tests: for the night (`gui-test`; no program on the disks asks yet).

---

## 570 · A program may say where it is (term-23, OSC 7)

[The entry](journal/570-term-23.md)

- `cargo test` in `console/`: 47 (1 ignored). New: `a_program_s_directory_is_taken_only_as_this_machine_s_path`:
  - `file:///home/a%20b` gives `/home/a b`, taken once;
  - `file://localhost/etc` with ST;
  - nothing from another host, from no `file://`, from no path, from a cut or bad escape, from `%00`, or from one too long;
  - `%0A` decodes, for the terminal's check to refuse.
- `term` built for x86_64 and AArch64, with no warnings.
- **Boot check, written now and run on the next test night** (`gui-test`'s third boot): `cat osc7`, a file saying `file:///docs` and then another machine's directory. The keys wait for the terminal's log line (`see:` reads the log, not the screen).
  - The log must say `program said its directory (5 bytes)`.
  - It must not say a directory was refused: another host's never reaches the check.
- Boot tests: for the night (`gui-test`).

---

## 571 · Links a program writes (term-24, OSC 8)

[The entry](journal/571-term-24.md)

- `cargo test` in `console/`: 50 (1 ignored). New tests:
  - `links_are_kept_with_their_cells_and_shown_underlined`;
  - `a_link_s_address_is_cleaned_cut_and_then_never_whole`;
  - `a_forgotten_link_s_cells_are_plain_never_another_s`.
- `cargo test` in `gui/`: 189. New tests:
  - `only_a_path_is_a_link_to_open`;
  - `a_link_opens_on_the_second_ctrl_click_only`.
- `term` built for x86_64 and AArch64, with no warnings. `KEPT_MARGIN`'s check fails the build when the margin is set beyond the room (checked with 400 KiB).
- **Boot check, run on the next test night** (`gui-test`'s third boot): `cat osc8`, a link with `file:///docs/hidden-address`, then `cat osc7`, whose log line it waits for. The log must never hold `hidden-address`.
- **Not boot-tested:** the Ctrl+click and the bar. gui-test has no Ctrl+click on a pane's text; the host tests are the proof.
- Boot tests: for the night.

---

## 572 · Find and replace with patterns, in linear time (edit-8)

[The entry](journal/572-edit-8.md)

- `cargo test` in `pattern/`: 11 pass (replace-all one pass: 1 MB, 100k matches, and `a|a.*b` on 1 MB of a's, both linear (edit-9: counted in steps); pathological patterns on 100k characters finish within seconds; linear scaling; 130,000 short patterns refused or run). `cargo test` in `gui/`: 195 pass. Fuzzed 120 s: no crash, no timeout. Boot tests: for the night.

---

## 573 · Patterns: a work budget, and Unicode (edit-9)

[The entry](journal/573-edit-9.md)

- `cargo test` in `script/`: 19 pass (properties, sorted tables). `cargo test` in `pattern/`: 14 pass, with no wall-clock limits: work is counted in steps, so a loaded night machine cannot flake them (the work budget: `a.*b|a` on 100k a's stops TooSlow; Unicode classes and `\p{..}`). `cargo test` in `gui/`: 197 pass, 193 + 4 (Replace All too slow leaves the text and undo untouched; scripts by property). Fuzzed 180 s with non-ASCII input: no crash, no timeout. Boot tests: for the night.

---

## 574 · SH1_KEYS without mailbox 83's workaround (sh1-keys-1)

[The entry](journal/574-sh1-keys-1.md)

- The merge of `watch-sweep-1` into `shell-17`: clean in TheTaaJ, clean in TheKernel.
- `EXPECT_SH1` looked for nothing that the removed line made.
- Boot tests: for the night (`boot64-test`, `aarch64-test`: the SH1 steps and their `ps` counts).

---

## 575 · term-18's boot check sees a directory as private (term-18-private)

[The entry](journal/575-term-18-private.md)

- `bash -n gui-test.sh`.
- The pattern was read against `servicefile::settings::log_line`'s format on `settings-private-1`: `[settings] {name}=({len} bytes, private)`.
- The merge of `settings-private-1` into `term-18` was clean.
- Boot tests: for the night (`gui-test`).

---

## 576 · desktop-12: the panel menu's search (K233's search launcher)

[The entry](journal/576-desktop-12.md)

- **Host:**
  - `cd gui && cargo test`: 160 + 4 passed, including 7 new launcher tests:
    - the whole list in order with nothing typed;
    - the four ranks in order, ties in the menu's order;
    - a word inside a name;
    - case;
    - what is typed and what is not (a first digit, a leading space, full at 24, Backspace);
    - Up and Down going round, typing choosing the first row again;
    - a row giving its program, and an empty row giving none.
  - `make user64` and `make unsafe-check` (AArch64 too, with clippy): passed.
- **For the night:** `gui64-test` and `aarch64-gui-test` gain a step after Ctrl+Escape: typing "fm", Backspace twice, "zz", Backspace twice, Down, Escape.
  - Three log lines are required: "fm" finds fileman alone; "zz" finds nothing; Down chooses counter in the full list.
  - Nothing is started there: one more window would change the numbers later checks rely on.
  - **Enter starting what was found** is the boot's last step, after every check that counts windows by number: Ctrl+Escape, "calc", Enter. It requires the search line (`"calc": calc - chosen calc`), `[display] menu: start calc, asked of the terminal's shell`, and `[calc] window N open`. calc is started nowhere earlier in that boot, so these lines are new when the step looks for them: a `see` takes any earlier line, and the drivers have no wait for the next line only.
  - **To change at the merge:** Track B's `focus-check-1` adds `next:` to every key sender (it matches only text after the last key sent) and switches the `see:` waits that could match a stale line. This branch doesn't contain it. Once it is merged, these last-step waits (`see:calc,-,chosen,calc`, `see:menu:,start,calc`, `see:[calc],window`) and the menu search step's become `next:`. Both branches change `gui-test.sh`, so the merge night will show the conflict there.
  - The click on the menu's second row (counter, nothing typed) goes through the same row-to-program lookup.

---

## 577 · search-1: files and settings found by name (K233's search launcher, its second part)

[The entry](journal/577-search-1.md)

- **Host:**
  - `cd gui && cargo test launcher`: 10 passed, including 3 new tests:
    - a walk of a made-up disk: nearest first, `/dev` not gone into, and stopping by count and by depth both said;
    - files found by their own names: "pics" finds the directory, not what is in it, and ".txt" finds both, nearest first;
    - what opens what: a directory, PNG and JPEG (any case), WAV, HTML, a text, `/.png`, and `Makefile`.
  - `make user64`: `search` builds.
- **For the night:** no boot step. `search` is a big program (about 0.5 MB), so it is in `APP_PROGRAMS` (desktop-5's rule), on the full disk but on no test disk: the test disks' free space stays as it was. A boot step belongs on a test that puts it on its disk. If one does, its place is after every check that counts windows by number, since it opens a window: `search readme`, Enter, then `[search] opened ... with edit`, waited for with `next:` (focus-check-1's).

---

## 578 · desktop-13: a wallpaper (K231)

[The entry](journal/578-desktop-13.md)

- **Host:**
  - `cd gui && cargo test`: 167 + 4 passed, including `gui::wallpaper`'s 4 tests (the same proportions show all of it; a wider picture loses its sides and a taller one its top and foot; nothing to show; each desk pixel reads inside what is shown), and the protocol's round trips with `Wallpaper` (1920 x 1080, and 0 x 0), with one side 0 or past SIZE_MAX refused both ways.
  - `make idl` (the generated `protocols/src/window.rs`, `window.h` and `docs/protocols/window.md`), `make idl-check`: passed.
  - `cd protocols && cargo test`: 41 passed, `window_requests_are_gui_s` with its 18 cases among them.
  - `make user64` and `make unsafe-check` (which builds the AArch64 programs too): passed. The display's new `unsafe` read has its SAFETY comment.
  - `tools/lanes-check.py` passed; `tools/ready-check.py` gave only "want exactly one journal", as every stacked branch does.
- **For the night:** gui-test's very last step, x86_64 only (the picture, `/www/look/tile.png`, is the web site's, which only that disk has):
  - Alt+Tab to the terminal (by number, round from calc), `view /www/look/tile.png`, then `w`, then `W` (view's key that takes the wallpaper away, added for this: `search` is not on the test disk).
  - Two screendumps of each state, since the frame may follow its log line. The best pair counts.
  - **Required:** `[display] wallpaper 64x32, from window N` and `[display] wallpaper: none, from window N`; at least 100000 desk pixels below the band changed by the wallpaper; at most 30000 still changed after it is taken away (a window drawn late changes at most view's 200x120).
  - The waits are for lines only this step makes (view runs nowhere before it). Once `focus-check-1` is merged they become `next:`.
  - The check itself was tried on the host on made-up 1024x768 pictures: a wallpaper drawn and then taken away passes; one never drawn, and one never taken away, each fail.

---

## 579 · browse-plan-1: browse's next steps, planned (K235)

[The entry](journal/579-browse-plan-1.md)

- `python3 tools/lanes-check.py`: passed. No code changed, so there are no tests to run.

---

## 580 · desktop-14: drag and drop (K233)

[The entry](journal/580-desktop-14.md)

- **Host:**
  - `cd gui && cargo test`: 172 + 4 passed, including `gui::drag`'s 5 tests (two for bug 2) (a shaky click stays a click; the label is the first line, cut and drawable; the label stays on the screen; a control character is never dragged; a drop is a paste's message) and the protocol's round trips with `Drag(1)` and `Drag(CLIPBOARD_MAX)`, with 0 and past CLIPBOARD_MAX refused both ways.
  - `make idl`, `make idl-check`: passed.
  - `cd protocols && cargo test`: 41 passed, `window_requests_are_gui_s` with its 20 cases.
  - `make unsafe-check`: passed. It builds the x86_64 and AArch64 programs. The display's new `unsafe` (reading the label from the mapping) has its SAFETY comment.
  - `tools/lanes-check.py` passed. `tools/ready-check.py` gave only "want exactly one journal", as every stacked branch does.
- **For the night:** by hand, or in a step once the drivers can aim at a logged place: `fileman /www`, a row dragged onto the terminal, then `[display] dropped ... on window 1` and the path at the prompt.

---

## 581 · desktop-15: the Super key, and snapping by keys (K233)

[The entry](journal/581-desktop-15.md)

- **Host:**
  - `cd input && cargo test`: 93 passed.
  - `cd gui && cargo test`: 171 + 4 passed.
  - `make idl`, `make idl-check`: passed.
  - `make unsafe-check`, which builds the x86_64 and AArch64 programs: passed.
  - `tools/lanes-check.py` passed; `tools/ready-check.py` gave only "want exactly one journal", as every stacked branch does.
- **For a night test:** the step in Limits.

---

## 582 · desktop-16: what a display restart lost - the wallpaper, and the windows' desktops (K231, K233)

[The entry](journal/582-desktop-16.md)

- **Host:**
  - `cd gui && cargo test`: 173 + 4 passed. `a_kept_window_reads_back_as_it_was` now also checks the desk: written, read back with minimised and motion beside it, and an older display's bytes reading as the first desk.
  - `make unsafe-check`, which builds the x86_64 and AArch64 programs: passed.
  - `tools/lanes-check.py` passed; `tools/ready-check.py` gave only "want exactly one journal", as every stacked branch does.
- **For a night test:** gui-test's display-crash step (K204) could check both:
  - set a wallpaper before the crash, then require `[display] wallpaper ... kept across the restart` after it;
  - send counter to desktop 2 (Ctrl+Alt+Shift+Right) before the crash, then require its window to be kept on desktop 2.

  It isn't added tonight (development only). It would also move the wallpaper step from the end of the boot to before the crash, so the window-number and pixel checks need a look then.

---

## 583 · desktop-17: translucent windows (K231)

[The entry](journal/583-desktop-17.md)

- **Host:**
  - `cd gfx && cargo test`: 19 passed, with `mixing_bytes_two_at_a_time_is_mix_for_every_value` (and `cargo test --release mixing`: every value) and `a_blend_mixes_by_alpha_and_cuts_as_a_copy_does` (half over black is 0x80 each; 0 leaves it, 255 copies; off every edge only what lands is mixed, nothing panics).
  - `cd gui && cargo test`: 174 + 4 passed, with `opacity_comes_in_steps_and_never_below_the_least` (every value of 0 to 255) and `a_kept_window_reads_back_as_it_was` (the opacity in byte 13's top bits, the desk and minimised kept beside it; the same step changes nothing).
  - `cd protocols && cargo test`: 41 passed; `window_requests_are_gui_s` has two Opacity cases.
  - `make idl` and `make idl-check`, `make user64`, `make unsafe-check` (x86_64 and AArch64 programs): passed.
  - `tools/lanes-check.py` passed; `tools/ready-check.py` gave only "want exactly one journal", as every stacked branch does.
- **For a night test:** gui-test could open `search` over `view`'s wallpaper and take a screendump: the search window's content pixels should differ from a solid draw by the picture behind (a few per cent of each channel at 247). Not added tonight (development only).

---

## 584 · desktop-18: window animations, and reduce motion (K231)

[The entry](journal/584-desktop-18.md)

- **Host:**
  - `cd gui && cargo test`: 181 + 4 passed, with `gui::animation`'s 7:
    - a kept reduce motion read whatever the file holds: `on`, `off`, a hand-edited line; 16 bad values refused (empty, case, `yes`, `1`, an escape sequence, a NUL, a byte-order mark, non-ASCII...); every value written reads back; a watched change taken only for exactly this name; the name valid for settingsd;
    - the curve: 0 to ONE, never going back;
    - an outline from the frame to the button, its bands inside it;
    - what is drawn depends only on the time (a frame 120 ms in is 120 ms's, whatever came before);
    - a frame draws over the last outline, and an ending shows the window;
    - skipped frames counted;
    - a second animation replaces the first, and never more than 8.
  - `cd protocols && cargo test`: 41 passed. `cd kernel/abi && cargo test`: 62 passed.
  - `cd gui && cargo test --test settings_retry`: 1 passed, `a_lost_settingsd_is_looked_for_again_doubling_from_2_s_to_60` (gaps 2, 4, 8, 16, 32, 60, 60, 60 s; due once each; back to 2 s after an answer; no wrap at the end of time).
  - `display.service` parsed by `servicefile::service` (a scratch program): `names` is its 11th grant, startup handle 10, as the display reads it; `uses settings.change`.
  - `make idl` and `make idl-check`, `make user64`, `make unsafe-check` (x86_64 and AArch64 programs): passed.
  - `tools/lanes-check.py` passed; `tools/ready-check.py` gave only "want exactly one journal", as every stacked branch does.
- **For a night test:** gui-test's minimise step could require `[display] animations ended: ... frames` after it, and then, after "reduce motion on" through `search`, that a minimise logs none. After `setting set desktop.reduce-motion on` and a display crash (K204), the display should log `asked settingsd`, then `reduce motion on`, and a minimise no animation. Then `service restart settingsd` (or killing it) should log `settingsd went - looking again in 2 s` and, 2 s later, `asked again`; a `setting set desktop.reduce-motion off` after that must still reach the display. A screendump 50 ms after opening a window over the wallpaper would show its content part mixed. Not added tonight (development only).

---

## 585 · desktop-19: the display's own state survives its restart, and kept windows draw again (K204's rest)

[The entry](journal/585-desktop-19.md)

- `cd gui && cargo test`: 182 + 1 + 4 (the session kept and read back, `Redraw` there and back).
- **For the night: `make gui64-test` and `make aarch64-gui-test`.** The crash step turns high contrast on, crashes the display, and turns it off. Look for:
  - `[display] session kept across the restart: contrast 1, light 0, reader 0, zoom 1, acceleration 0, desktop 1` (acceleration 1 on AArch64);
  - then `[counter] high contrast on`, `[counter] asked to draw again` and `[counter] high contrast off`.
- The focus is put on the terminal (window 7) by two Alt+Tabs before `display contrast off` is typed. If that ever fails, the test says so: "the terminal did not get the focus after the restart..." or "...is not 7".
- By hand: `make run64`, then `display contrast on`, `counter &`, Alt+Tab back, `display crash`. The desktop comes back in high contrast, with counter's window drawn in it.

---

## 586 · ime-3: Korean typed on the two-set layout (K234)

[The entry](journal/586-ime-3.md)

- **Host:**
  - `cd input && cargo test`: 101 passed.
    - `input::hangul`'s 6: words as a Korean keyboard types them (안녕하세요, 한국어, 감사합니다, 사랑해, 완료, 의자, 귀엽다, 쌍, 예굿); finals moving on to a vowel (가바, 갈가, 읽어, 없어, 업서); lone jamo; the tables Unicode's (가 and 힣 at the ends, every key a jamo of the tables); where each syllable begins; any keys at all bounded and never panicking.
    - `a_key_that_is_no_text_commits_then_passes_in_every_method`: Left, Right, Up, Down, Home, End, Tab, Page Up and Down, Delete, Insert, F5 and an unknown key, in pinyin, Devanagari and Hangul - passed alone with nothing composed, committed and passed with something composed; Shift, Control, Alt and Caps Lock commit nothing; Escape gives up in pinyin and Devanagari and commits in Hangul. Pinyin's own test now checks a sign is still held and Up commits.
    - `ime`'s new `hangul_commits_each_syllable_as_it_is_finished`: 안 committed at the second ㄴ, 가 at the vowel that takes its final, a sentence with a space and a full stop as the window gets it, Enter, Backspace a jamo, Escape, bounded keys.
  - `cd ttf && cargo test --test ime_words`: 2 passed. The new `the_hangul_methods_words_are_in_the_disks_font` types a sentence ("안녕하세요. 한국어로 씁니다! 감사합니다") and checks each syllable, and each jamo the layout types, is in `fonts/disk/NotoSansCJK-Regular.ttf`.
  - `make user64` and `make unsafe-check` (x86_64 and AArch64): passed. `tools/lanes-check.py` passed; `tools/ready-check.py` gave only "want exactly one journal", as every stacked branch does.
- **For a night test:** gui-test's ime step could start `ime hangul`, turn it on with Ctrl+Space over the terminal, type "dkssud" and space, and require the terminal to show 안녕; then "rk" and Left, and require 가 before the cursor's move (the `committed "가" before a key that is no text` line) (a screendump, or the display's `[display] the input method typed "안"` lines). Not added tonight (development only).

---

## 587 · ime-4: Japanese kana typed in romaji (K234)

[The entry](journal/587-ime-4.md)

- **Host:**
  - `cd input && cargo test`: 108 passed.
    - `input::kana`'s 5: words as a Japanese input method types them (こんにちは both ways, ありがとう, とうきょう, にほんご, かんじ, おんな, きって, まっちゃ, ざっし, しんぶん, らーめん, ふじさん, the Kunrei spellings, っ by xtsu and ltu); an n at the end waiting until finished (かn, かん, かny, かにゃ); katakana (コーヒー, コンピューター, ヴ); capitals and bounded output; every table spelling letters and every kana kana, none twice.
    - `a_windows_key_bytes_are_read_as_the_key_they_are`: every key `terminal_bytes` sends bytes for reads back as itself (19, with ü and €); the other terminals' spellings; Ctrl and Alt with the arrows, Alt+B and Ctrl+K are keys that are no text; F1-F12 read back as themselves, and `ESC [ 16 ~` (no key) as no text; empty, broken UTF-8 and two characters never text.
    - `kana_is_shown_as_typed_and_committed_in_hiragana_or_katakana` (with F7 and Ctrl+K committing katakana, and both passing with nothing composed), and the kana method in `a_key_that_is_no_text_commits_then_passes_in_every_method` (13 keys) and its Escape case.
  - `cd ttf && cargo test --test ime_words`: 3 passed. The new `the_kana_methods_words_are_in_the_disks_font` types a sentence and コーヒー and checks every character, and every hiragana and katakana the method can type, is in the disk's CJK font.
  - `make user64` and `make unsafe-check` (x86_64 and AArch64): passed. `tools/lanes-check.py` passed; `tools/ready-check.py` gave only "want exactly one journal", as every stacked branch does.
- **For a night test:** gui-test's ime step could start `ime kana`, turn it on over the terminal, type "konnichiha" and space, and require こんにちは in the terminal; then "ko-hi-" and Ctrl+K, "tesuto" and F7, for コーヒー and テスト; then "ka" and Left, for か before the cursor's move. Not added tonight (development only).

---

## 588 · touch-1: a touchscreen's gestures (K232)

[The entry](journal/588-touch-1.md)

- Host:
  - `abi`: `a_touch_message_goes_there_and_back` (63 tests);
  - `input`: `touch::fingers_come_move_and_go_as_frames` and `a_slot_past_the_kept_ones_and_strange_values_harm_nothing` (110);
  - `gui`: `tests/gesture.rs`, 7 recordings (tap, drag, long press, a long press seen only at the next frame, scrolling both ways, two fingers at once, a second finger in a drag, other thresholds) (181 + 8, with `on_desktop` at full HD and 4K);
  - `protocols` (41), `make idl idl-check user64 unsafe-check`.
- **For a night test, after Track E's change:** boot with `-device virtio-multitouch-pci` and send touches with QMP's `input-send-event` (`mtt` events: begin, update, end, slot, tracking id, x, y). A tap on a window's button must log `[display] left button at`. Held 700 ms, it must log `right button`. Two fingers moved over the terminal must scroll it.

---

## 589 · reader-queue-1: the display's own words first (K127)

[The entry](journal/589-reader-queue-1.md)

- Host: `gui/tests/speaker_queue.rs` (3: the cut-off rule, the order and dropping, the kind byte); `gui::protocol`'s event test (`SpeakAfter` there and back, never empty, never past SAY_MAX); gui 181 + every test file; protocols 41; `make idl idl-check user64 unsafe-check`.
- **For a night test, with Track B's arm:** `speech64-test` with the reader on and a window that says its line on focus (`edit`). The speaker must log `said:` for the display's "Window: ..." before the window's line, with no `cut off by newer text` between them.

---

## 590 · The terminal says a window's own text after the display's (reader-queue-term-1)

[The entry](journal/590-reader-queue-term-1.md)

- `cargo test` in `gui/`: 182. New: `a_window_s_text_is_said_after_the_display_s_words` (Speak, SpeakAfter, empty and bad text; through the protocol and back).
- `term` built for x86_64 and AArch64, with no warnings.
- Merge-tested with `voice-1`: the code merges clean and `term` builds.
- Boot tests: for the night, with reader-queue-1's `speech64-test`.

---

## 591 · layouts-1: UK, Spanish and Italian keyboards (K234)

[The entry](journal/591-layouts-1.md)

- Host:
  - `input`, 114 tests, 4 new: `the_uk_layout_has_its_pound_hash_and_backslash`, `spanish_has_its_letters_and_dead_accents` (´a, `e, ¨u, Caps on ñ ç, AltGr's signs, the dead ~ then n), `italian_has_its_accented_letters_and_altgr_signs`, and `every_layout_has_a_name_it_is_found_by_and_whole_tables`;
  - `make user64 unsafe-check`.
- **For a night test:** gui-test's layout step could switch to `es` and type `´` `a` and `ñ`, then require `á` and `ñ` at the shell's echo. Not added tonight (development only).

---

## 592 · video-1: films in a window (K236)

[The entry](journal/592-video-1.md)

- **Host:**
  - `image`, 20 tests, 7 of them the AVI reader's:
    - a film read and its frames decoded;
    - `rec` lists, and the index finding each frame;
    - silent films and files without an index;
    - a file cut short;
    - every limit (4K and one pixel more, top-down, 120 and 121 frames a second, rates of 0, H264, four bad sounds, nine streams);
    - sizes reaching past their lists, a frame over FRAME_MAX, an index entry outside `movi`, an `idx1` reaching past the file;
    - every prefix and every byte changed in the first 600, never a panic;
  - and the JPEG decoder's new test, fractional sampling refused (bug 1).
  - `make user64 unsafe-check`, lanes-check.
- **Fuzzing** (`tools/fuzz.sh run 600 avi jpeg`, `FUZZ_JOBS=2`, twice): the first run found bug 1 in both targets (9 and 7 crashes, one cause). After the fix: `avi` 600 s, coverage 3041, corpus 1030, no crash; `jpeg` 600 s, coverage 2423, corpus 671, no crash.
- **For the night test: `video64-test`** (new, in `TEST64_PARTS`; written, not booted - development only). It builds `build/test-clip.avi` with `make test-clip`, puts it and `video` on a 16 MiB test disk, boots a PC with QEMU's Intel HD Audio card recording to a WAV file, and types `video test-clip.avi &`. `kernel/kernel64/scripts/video-test.sh` then requires:
  - `[video] test-clip.avi: 160x120, 10.0 frames a second, sound 22050 Hz 1 channel(s)` and `playing from 0 ms`, and no `no sound card`;
  - `played to the end: N frames shown, M passed over` with N at least 1 and N + M = 30, the clip's frames (under KVM N should be near 30; under TCG on a busy night, fewer);
  - in the recording (`wav-tones.py`), 440 Hz within 5% for at least 2.4 s of the film's 3 s, its pieces added up;
  - no failure from the driver, and no kernel panic.

---

## 593 · paint-1: a drawing program (K236)

[The entry](journal/593-paint-1.md)

- **Host:**
  - `image`, 24 tests (4 new):
    - `deflate`: what is written inflates to what was given - empty, one byte, repeats, one run of 1000 (distance 1, lengths of 258), 100000 bytes of few symbols, and every length from 3 to 258; and a flat 2.3 MB is made smaller than 1%;
    - `png`: random pictures of 1x1, 1x9, 9x1, 37x29, 64x64 and 300x7, opaque and not, three seeds each, decode to the same picture, with colour type 2 or 6 as they should; every test PNG of the crate decoded, encoded and decoded again, the same; a painted 1024x768 is under 40 KB, and 512x512 of noise is split into several IDAT chunks and still decodes.
  - `gui`, 187 tests, 6 of them the canvas's: the limits (1920x1200 and one row more, 0, 4097 a side, wrong pixel counts); a stroke with a 60-pixel jump has no gap and undo takes it back exactly; the brush is round and clipped at the edges, off the canvas paints nothing and adds no step, a radius of 1000 is 32; undo in order, and past 64 steps the oldest go (the 10 oldest dots stay after undoing all); two 9.2 MB clears keep only one step within 16 MiB; saving clears "changed" and undo sets it again.
  - The test's own PNG reader (Python's zlib and the five filters, in `paint-test.sh`) was run on the host against a 640x400 picture `png::encode` wrote: it read it exactly.
  - `make user64 unsafe-check`, lanes-check.
- **Fuzzing** (`tools/fuzz.sh run 600 png_encode png`, `FUZZ_JOBS=2`): `png_encode` 600 s, coverage 310, corpus 489, no crash and no difference; `png` 600 s, coverage 542, corpus 249, no crash.
- **For the night test: `paint64-test`** (new, in `TEST64_PARTS`; written, not booted - development only). It puts `paint` on a 16 MiB test disk (`make-test-disk`'s third argument), boots, types `display accel 0` (so the mouse lands to the pixel), then `paint pic.png &`, and with the PS/2 mouse:
  - drags a stroke from (450, 380) to (580, 380) in black, then one from (450, 420) to (580, 420) in red (key 3) - inside a 640x400 canvas wherever its window is put;
  - Ctrl+Z, Ctrl+S, Escape; then `paint pic.png &` again and Escape.
  - The log must say: `pic.png: 640x400 (new)`; the display's `left button at (450, 380)` and `(450, 420)`; `undone`; `saved pic.png: N bytes`; `pic.png: 640x400 (opened)`; `closed: 1 strokes kept for undo` and `closed: 0 strokes kept for undo`; and no kernel panic.
  - Then `pic.png` is taken off the disk and read on the host with Python's zlib (not TheTaaJ's decoder, which would agree with its own encoder): every CRC right, 640x400 RGB, only black and white in it (the red stroke undone), and a black run of 120 pixels or more (the first stroke, 130 across). No `pic.png.saving` may be left.

---

## 594 · 594 - chooser-1: a file chooser for every application (K279)

[The entry](journal/594-chooser-1.md)

- Host: `fileserver` save 3 (links, mode and attributes, failures);
  `gui` 212 (`gui::chooser` 8: plain names, joins, messages both
  ways, the browser's keys, the replace question, the type-ahead, the
  save's ending; the window protocol's Choose, Done and Chosen and their
  refusals), `protocols` 43 (the generated encoders against gui's),
  `abi` 63, `servicefile` 11; `make idl idl-check`, `make user64
  unsafe-check` (the kernel linted with the chooser built in), lanes-check.
- Boot (written, not booted - by the night run): `chooser64-test` in
  test64 (`kernel/kernel64/scripts/chooser-test.sh`). paint saves a new
  picture through the chooser; a second save is asked before replacing,
  `n` and Escape cancel it, `y` replaces it; Ctrl+O opens it again by
  typing its name; `choosecheck twice` is refused a second request and
  never sends a path; `choosecheck abandon` is given a file, writes to it
  and ends - the chooser removes `picture.png.saving`. The disk is then
  read on the host: picture.png is the 641x400 PNG saved in step 2, and no
  `.saving` is left.

---

## 595 · chooser-edit-1: the editor on the file chooser (K279's rest, for `edit`)

[The entry](journal/595-chooser-edit-1.md)

- **Host:** nothing new to test on the host; the editing is `gui::text`'s, unchanged. `edit` builds on both architectures.
- **For the night: `make chooser64-test`.** Look for:
  - `[edit] a new text, no file: files through the chooser only`;
  - `[chooser] choice 7: /untitled.txt saved`;
  - `[edit] saved untitled.txt through the chooser: 13 bytes, 1 lines`;
  - `[edit] unsaved changes: ctrl+o again to drop them`;
  - `[edit] opened untitled.txt through the chooser: 1 lines, 13 bytes`.

  Then untitled.txt on the disk holds `hello chooser`.
- `make edit64-test` and `languages64-test` should pass unchanged (the save's log line is the same; their menu checks are on Search, or after the menu closes). Their saves now go through `fileserver::save`. note and languages are plain files, so a follow, a mode copy and a rename replace the old in-place write.
- By hand: `make run64`, `edit &`, type, Ctrl+S, Enter in the chooser; Ctrl+O, pick it again.

---

## 596 · The next stall leaves evidence (cat-stall-1, K?-cat-stall)

[The entry](journal/596-cat-stall-1.md)

- `make boot64-test`: passes as before. A boot whose last typed line does not run now also leaves `build/serial64.log.stall` ("== info registers -a", "== info pic", "== info irq", "== info lapic (CPU N)"), and qemu-boot says "more on the stall in ...".

---

## 597 · AArch64's typed boots leave evidence too (cat-stall-2, K?-cat-stall)

[The entry](journal/597-cat-stall-2.md)

- `make aarch64-keys-test`: passes as before. A boot whose last typed line does not run now also says "serial-type: the last line typed did not run" and leaves `LOG.cpus` and `LOG.stall` beside its log.

---

## 598 · A typed line no longer lost when its program ends first (cat-stall-3, K?-cat-stall)

[The entry](journal/598-cat-stall-3.md)

- `cargo test` in `lineedit/`: 21, 3 new in `typed::tests`:
  - one piece each time it asks, nothing when not asked;
  - Ctrl+D ends the input, and the rest is kept;
  - a failed send keeps every line, in order.
- `shell` built for x86_64 and AArch64, with no warnings.
- Boot tests: for the night (`boot64-test`, which types `cat long` and the next line).

---

## 599 · The shell's wildcards and cd reach into /mnt (shell-glob-1)

[The entry](journal/599-shell-glob-1.md)

- `shell` and `ls` built for x86_64 and AArch64, with no warnings.
- Every book quote of the two changed files was compared with the file, by script: all match.
- `sh -n mnt-test.sh`.
- **Boot check, written now and run on the next test night** (`mnt64-test`, `aarch64-mnt-test`, both FAT disks):
  - `echo /mnt/h*` must print `/mnt/hello.txt`;
  - `cd /mnt/made; echo in c*; cd /` must print `in copy.txt`.
- Boot tests: for the night (also `boot64-test`: its registry lines, since the shell now sends one List at start).

---

## 600 · Jobs in scripts, as at the keyboard (shell-4b, J84)

[The entry](journal/600-shell-4.md)

- `rustc --edition 2021 --test libc/src/sh.rs -o sh-test && ./sh-test` (as `make libc-test` runs it): 49 tests, among them `wait_jobs_and_the_last_jobs_number_are_the_systems` and `background_lists_are_started_and_not_waited_for`.
- `make boot64-test` (and the AArch64 and UEFI boots, which type the same keys where the disk has `/bin/sh`) types:

      sh -c 'echo a > j1 & j=$!; false & wait $j; echo waited $?; wait $!; echo bgstatus $?; wait 99999; echo unknown $?; wait; jobs; echo jobs $(cat j1)'

  and expects `waited 0`, `bgstatus 1`, `unknown 127` and `jobs a`, each at the start of a line. `jobs` printed nothing: every job had been waited for.

---

## 601 · The shell at the keyboard writes and captures bytes (shell-bytes-1)

[The entry](journal/601-shell-bytes-1.md)

- `shell` built for x86_64 and AArch64, with no warnings.
- Boot tests: for the night.

---

## 602 · The night's batch 8, built (night-b8)

[The entry](journal/602-night-b8.md)

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors, no warnings. The host tests: 493 pass. `abi`: 77 pass.
- **`user`:** checked for x86-64, AArch64 and RISC-V: no errors, no warnings.
- **`libc`:** checked for x86-64, AArch64 and RISC-V. `rustc --test libc/src/sh.rs`: 61 pass (K's `REGULAR`).
- **Host tests:** `console` 50, `fileserver` 157, `gfx` 19, `gui` 255 (with `toolkit_api`), `image` 24, `input` 120, `lineedit` 126, `pattern` 14, `protocols` 43, `script` 19, `servicefile` 13, `speech` 19, `ttf` 24.
- **Scripts:** `bash -n` on `gui-test.sh`, `mnt-test.sh`, `pipe-test.sh` and `tools/fuzz.sh`.
- **The rest:** `make idl-check`, `tools/lanes-check.py`, `tools/marker-check.py`, `tools/journal-check.py`. `ready-check --full` is not run here: the runner runs it before the batch's test64 (the coordinator's word).
- **The night's boot tests** (`terminal-shell.md`'s table):
  - `gui64-test` and `aarch64-gui-test` (the terminal, and desktop-19's crash step with B's `next:` waits);
  - `aarch64-keys-test`, `edit64-test` (with F's `edit +LINE FILE` and `FILE:LINE`), `shell64-test`, `speech64-test`;
  - `chooser64-test` (step 6: `edit` with no FILE), `languages64-test`;
  - `pipe64-test` (`background`), `mnt64-test` and `aarch64-mnt-test` (the wildcards, and our `df`);
  - `boot64-test` (`EXPECT_JOBS`, `EXPECT_C`'s four lines), `aarch64-test`.

## Merged forward (2026-12-12)

`night-b2` was moved: its FP self-test fix (TheKernel 7a6f2cb), then `main` merged in, with batches 1 and 3 and the test disks' sizes worked out (TheKernel d239df3, TheTaaJ bb57b828). This batch was built on the old `night-b2`, so `night-b7`, already merged forward, was merged into it, in both repositories (a fast-forward push, nothing forced). It merged with no conflict; this batch's test disks are BOOT_TEST_DISK_BLOCKS, which main keeps.

## A safety comment missing (2026-12-13)

- Evidence: `make unsafe-check` on `night-b19` (TheJat-WSL's post 61) refuses `term.rs`'s write of `SETTINGS`: "unsafe block missing a safety comment". The line is term-13's, in this batch first.
- Cause: one comment named both statics, but the check wants one above every block.
- Fix: the second block has its own. `quota.rs` and `descriptors.rs`, refused with it, have theirs from `main` and `night-b7`.
- Proof: the same clippy lints on `user` for x86-64: clean.

## The shell did not link for RISC-V (2026-12-13)

- Evidence: this batch's ready-check on `main` with `night-b7` (3 minutes in, no test run): `rust-lld: undefined symbol: taaj_shell_signal_entry`, building `shell` for `riscv64gc-unknown-none-elf`.
- Cause: shell-7's signal entry is assembly, written for x86-64 and AArch64; the RISC-V programs (K169) are built from the same list as AArch64's. `cargo check` and clippy do not link, so they say nothing.
- Fix: the same entry for RISC-V: the signal's bit set in `CAUGHT` (`amoor.d`), then `signal_return` with the context - the registers are the kernel's convention (`traps.rs`: a0 the signal, a1 the context, the call's number in a7).
- Proof: `make user-riscv64` links every program; the instructions read back from `shell`. No boot traps a signal in the shell on RISC-V: the entry is built there, not run.

## What the first full test found (2026-12-13, try 2: 16 parts failed)

Faults in the system: 1, 2, 3, 9 and 10. The others are the tests' own. Each failed at its own check, with the PC's memory free.

1. **settingsd kept the channel of a watcher that had ended (a leak).**
   - Evidence: `boot64-test` and `boot64-uefi-test`, the same in both: "running programs left processes, threads or channels behind": 104 channels at the first `ps`, 105 at the last; `settingsd` 5 handles, then 6, and no other program differs.
   - Cause: a watcher's channel was let go of only when a change of what it watched could not be sent to it. The display watches `desktop.reduce-motion` (desktop-18), which the test never changes; the test ends the display, the new one watches too, and the old one's channel stayed. Any program that watches and ends did the same.
   - Fix: settingsd's wait takes the watchers' channels too, and closes one whose other end has gone. At most `WAIT_HANDLES_MAX` in one wait; the rest go at a change, as before. A handle that cannot be waited on is refused at `Watch`, as it would end the wait for every client.
2. **init did not start a program for the shell while it waited for the shell's end.**
   - Evidence: `power64-test`, pc-off: `[registry] shell gave write`, then nothing for 3 s, `[init] shell needed SIGKILL`; no `termsaved` on the disk.
   - Cause: the shell's TERM trap runs `write`, and programs are started by init, which at a shutdown only waited for the shell: each waited for the other. stop-1 and stop-2 were not booted before this batch.
   - Fix: `end_gently`, at a shutdown, serves the shell's requests while the grace lasts. The process is looked at first: once it has ended, nothing more is started. `stop_service` (one service stopped) is as it was. From `night-b13` on `shut_down` has a third caller, which needs the new argument when main is merged into it.
3. **A closed terminal's HUP trap had its own program hung up on.**
   - Evidence: `gui64-test`: the HUP trap's `notify` ended before its notification was shown.
   - Cause: with the terminal gone, `attend` sends SIGHUP to every job each time it finds it gone, so also while the trap's own command ran.
   - Fix: `hung_up`: once the hang-up has been dealt with, what the trap starts is left alone.
4. **gfx's `blend` was not tested on a format whose channels are not bytes.**
   - Evidence: `coverage`: `gfx` below its floor of 100% (desktop-17's `else`, two lines).
   - Fix: a blend on 5-6-5, against the value worked out by hand. Proof: 626 lines, none uncovered.
5. **`chooser64-test` counted 6 file choosers; its steps open 8** (chooser-edit-1's `edit` with no FILE came after the count was written). The count is 8.
6. **`gui64-test` typed the wallpaper's command into the counter.** After the display's crash the terminal is window 7, and one Alt+Tab reaches window 6. Two now.
7. **`usb64-test` took poweroff for a crash.** It refused any `[init] usb ended`, and since stop-1 init says `ended on SIGTERM` of every service it stops. It looks for `ended with code`, as a crash says. The other scripts with such a check do not switch off.
8. **`debug64-test`, every step passed, failed on an NMI the boot script sent.**
   - Evidence: `forever` exits with code 0 and the shell runs on, then `CPU EXCEPTION 2: non-maskable interrupt`, the CPU idle; `qemu-boot: the last line typed did not run`.
   - Cause: the last line, `x 0 1`, is typed to `debug`, not to the shell, so the shell never says it ran it. The script took that for a stall - harmless while it only read the registers; `cpus_now` also sends an NMI, which this kernel reports as a crash. The bug section above says none that passed ends that way: this one does, by the other way into the same function.
   - Fix: no stall if the shell has run a line since the last Enter. Of the logs since 2026-12-12 18:00, this test's alone ends so.
9. **The terminal drew a row with any character beyond ASCII without its styles.**
   - Evidence: `languages64-test` and `aarch64-languages-test`: "term did not load DejaVuSansMono-Bold.ttf", nothing in 90 s; in the last picture the three `é` (bold, bold italic, italic) are the same plain letter, pixel for pixel.
   - Cause: such a row is drawn by `draw_row`, which laid the styles aside since K269 ("the bitmap font's alone"). term-14 marked the faces wanted in `cell`, where only ASCII rows go: in the bitmap face its fonts could never be asked for. Underlines were lost there too.
   - Fix: `Glyphs::draw_line_styled`, a style per item; `draw_row` gives each item's, the ASCII ones' too, and draws the underlines. Host test: a line of two `é`, the second bold.
10. **The editor's second question came only at the next key, which was lost.**
   - Evidence: `edit64-test`: Ctrl+R, "line", then "LINE" typed: `the dialog answered: INE`; the question "replace this one" never came.
   - Cause: `answered` gave the editor the answer but did not look whether it now asks something else; only the next key's `feed` did, and took that key. edit-1 as written: not the merge's, and not booted before.
   - Fix: `answered` asks at once, after a text and after Replace.
11. **`video64-test` measured the film's sound as 0 Hz.**
   - Evidence: the recording is 440 Hz, 12000 high, 3000 ms; `wav-tones.py` says 0 Hz.
   - Cause: it counted a change of sign only as a loud step between neighbouring samples, as a square wave makes; a sine's step at zero is 752 at most, under the 1638 asked for.
   - Fix: counted between loud samples. That recording: 440 Hz. `audio64-test`'s five tones stay within their limits (the mixed one 441 Hz, 465 to 469 before).
12. **`aarch64-gui-test` took the light theme's picture too early.** 50516 pale pixels of 100000 asked for; the picture shows the terminal drawn pale down to a quarter of its rows. The terminal says the theme is on before it draws. The picture is now taken eight times, 0.2 s apart, the last kept. `gui64-test`'s own picture had 195668.
13. **`idl-check`: `docs/protocols/chooser.md` was written before `text16` had its sentence** (ntfs and the chooser came from different lines). `make idl` again; the Rust and the C were as they should be.
14. **`edit64-test` and `aarch64-edit-test` typed `+` and `:` as the names of keys.** QEMU refused them (`Parameter 'data' does not accept value '+'`), so edit-3's `edit +2:3 utf8` and `edit utf8:9` were never typed; bug 10 failed the test first. Its keys come from `key-names.py` now.
15. **Replacing one match at a time never ended if what was put in matches again.**
   - Evidence: `edit64-test`, booted with bug 10's fix: "line" replaced with "LINE", then `asked in a dialog: replace this one` at the same place, again after each answer.
   - Cause: `find` goes round the text, and a search in small letters takes any case: it found the "LINE" it had put in. edit-1's tests replaced with words that do not match.
   - Fix: `next_to_replace` goes round once, to where it began (counted from the text's end after the turn, as what is replaced before that place moves it). Host test: three matches from the middle, longer and shorter; one replaced by itself.
16. **`gui-test.sh` looked for `has the keys (Right)` with the brackets bare**, a group to `grep -E`, so a line that was there did not match. Escaped. Found in the retry of try 2, which got past fault 3 by its timing.
17. **`gui-test.sh` counted window 6 as open at the picture**: the counter for the crash is started right after it, and stays. The check reads the log up to that start now. With 16 and 17, every check of the first two boots passes over the saved files of one run (the script's checks alone, none stopping at the first failure).
18. **`aarch64-gui-test` looked in the log for what the shell writes to its window** (`raw: 1b 5b 30 6e` and three more, term-6, -8 and -12). On AArch64 the log is itself a screen, and `tell` writes to one place. The PC's boot checks the four; the AArch64 one no longer looks.
19. **`gui-test.sh`'s third boot typed `cat osc8` in the wrong directory**: the pane with the keys is one the terminal puts back in `/bin` (term-18, as it should), and the files are in `/`: "osc8: no such file or directory". Typed by their whole names now.
20. **`gui-test.sh` took `cat`'s own output for the terminal logging a link's address** (term-24): the PC's log has what a program writes, as it is. Only the terminal's and the display's own lines are looked at now.

**Not fixed here: `aarch64-thread-test` hung once (K65).** `threadcheck`'s `lent_priority`: its four threads at nice 5 hold the four CPUs (the registers in `thread.log.stall`, at the busy threads' loop in the program's code), the client waits for an answer that never comes. Read in the kernel: a server gives its loan back (`served`) before it is in the queue of those who wait; if it loses its CPU in between, the next call finds nobody to lend to, and at nice 19 it never runs again. The scheduler is not this batch's; the fix goes on a branch of its own, with a test.

**Proof.** Booted with the fixes, each part alone under the test lock, on this batch with main merged in (2026-12-13, 04:17Z to 05:31Z): `idl-check`, `debug64-test`, `power64-test`, `usb64-test`, `edit64-test`, `languages64-test`, `video64-test`, `audio64-test`, `chooser64-test`, `boot64-test`, `boot64-uefi-test`, `coverage`, `gui64-test`, `aarch64-languages-test`, `aarch64-gui-test` and `aarch64-edit-test` pass. In `boot64-test` the first and the last `ps` count the same channels. The whole `make test64` is the batch's third try.

**For the next batch of this kind:** one fault hid the next in three of these tests. Their checks run over the saved files of a boot with none stopping at the first failure (`fail` only saying so, the boots left out) named four more at once, with no boot.

**Not fixed here: OSC 52 never sets the clipboard (term-17).** With `terminal.clipboard-write=allow` the terminal says "program set the clipboard: 5 bytes" and shows its notice, and the display refuses the copy in the next line: "offered a copy nobody asked for". Since K120 the display takes a copy only from a window it has asked (`copied`, `copy_asked`), and the terminal hears nothing back. It fails closed: nothing reaches the clipboard that should not. `gui-test.sh` looks at the terminal's line alone, so it passes. To be decided: how the display knows that the user allowed it (it can read the setting itself), an answer to the terminal, and a test that pastes the five bytes.

---

## 603 · 603 - chooser-view-1: `view` through the file chooser (K279's rest)

[The entry](journal/603-chooser-view-1.md)

- Host: nothing new to test on the host - `view`'s change is the window
  and the chooser's answer (gui::chooser and the protocol are chooser-1's
  tests). `make user64 unsafe-check`, lanes-check.
- Boot (written, for the night run): `chooser-view64-test`.
- **For whoever merges with `chooser-edit-1`:** both branches change
  K279's row in `docs/items/era-19.md`, its line in `docs/lanes.md`, and
  chapter 15's "A file chooser, in brief" - keep both branches' words.

---

## 604 · 604 - chooser-media-1: `player` and `video` through the file chooser (K279's rest)

[The entry](journal/604-chooser-media-1.md)

- Host: `fileserver` 90 (the new any-offset test with them),
  `make user64 unsafe-check`, lanes-check.
- Boot (written, for the night run): `chooser-media64-test` in test64
  (`chooser-media-test.sh`, a PC with the HD Audio card): `player`, then
  `tone.wav` picked in the chooser - read and played to the end;
  `video`, `test-clip.avi` picked - its headers read and all 30 frames
  gone through (shown or passed over) through the chooser's handle; a
  third request cancelled ends `video`. The sound is not measured here:
  `audio64-test` and `video64-test` measure `player FILE` and `video
  FILE`.
- **For whoever merges with `chooser-edit-1`:** K279's row, its lanes
  line and chapter 15's "A file chooser, in brief" are changed on both
  sides - keep both.

---

## 605 · ime-5: several input methods in one ime, switched by F8 (K234)

[The entry](journal/605-ime-5.md)

- **Host:** `cd input && cargo test --target x86_64-unknown-linux-gnu`: 118 tests pass. Four are new:
  - `methods_are_named_in_order_once_and_pinyin_with_none`;
  - `f8_turns_through_the_methods_and_back_to_the_first` (with F8's bytes as `terminal_bytes` sends them);
  - `a_switch_commits_what_is_composed_and_starts_the_next_method_empty`: every method to every method, plus nothing composed;
  - `after_a_switch_the_new_method_types_as_it_does_alone`: 가, F8, か, and back to Hangul's 한; pinyin's candidates after Devanagari.
- **`user`:** `cargo check --release --bin ime`, for x86-64 and AArch64: clean.
- **`gui-test.sh`:** `bash -n` passes.
- **For the night:** `make gui64-test`. Its ime part ends with `echo 가か` from the two methods, one after the other.

---

## 606 · ime-6: kanji for the Japanese method - a small dictionary, offered as numbered candidates (K234)

[The entry](journal/606-ime-6.md)

- **Host:**
  - `cd input && cargo test --target x86_64-unknown-linux-gnu`: 123 tests pass.
    - New: `kanji`'s 3; `kana_offers_the_kanji_of_the_whole_reading_and_a_digit_commits_one` (日本, the third of かみ, a digit past the words, no word, space, a last n); `devanagari_and_hangul_show_no_pinyin_candidates`.
  - `cd ttf && cargo test --target x86_64-unknown-linux-gnu --test ime_words`: 4 pass. New: `the_kanji_dictionarys_words_are_in_the_disks_font`. Every reading and every word of the dictionary is in `fonts/disk/NotoSansCJK-Regular.ttf`, and a sentence typed with the method gives 私は日本語を勉強しています。.
- **`user`:** `cargo check --release --bin ime` for x86-64 and AArch64: clean.
- **`gui-test.sh`:** `bash -n` passes.
- **For the night:** `make gui64-test`: its ime part ends with `echo 가か日本`.

---

## 607 · The theme in the settings window (theme-1, K231)

[The entry](journal/607-theme-1.md)

Start: `make run64`, then the desktop's menu, `settings`.

| Type | You should see |
|---|---|
| Click "light" in the Theme row | the frames, the panel and the desktop turn pale; the settings window too; its status line says `Theme: light` |
| Click "dark" | back to the dark theme |
| High contrast "on", then "off" | high contrast wins while on; off, the theme chosen before comes back |

---

## 608 · settings-layouts-1: every keyboard layout in the settings window (K234)

[The entry](journal/608-settings-layouts-1.md)

- `make user64` builds it. The boot tests that open the settings window (edit-test's `Enter` on "Pointer speed 0") press only the first button, which has not moved.
- **For a night test:** with layouts-1 merged, Tab to "es" and Enter. The display must log `[display] keyboard layout: es`.

---

## 609 · touch-2: hid sends a virtio touchscreen's fingers to the display, and the touchscreen boot test (K232)

[The entry](journal/609-touch-2.md)

Host tests, done: `virtio` 32 (5 new `kind()` cases), `cargo check --bins` for both CPUs. Boot test, for the next night: `make aarch64-touch-test` (a tap, a long press, two-finger scroll and a drag on QEMU's virtio-multitouch-device).

---

## 610 · The night's batch 9, built (night-b9)

[The entry](journal/610-night-b9.md)

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors, no warnings. The host tests: 493 pass. `abi`: 77 pass.
- **`user`:** checked for x86-64, AArch64 and RISC-V: no errors, no warnings.
- **`libc`:** checked for x86-64, AArch64 and RISC-V.
- **Host tests:** `fileserver` 158, `gfx` 19, `gui` 255 (with `toolkit_api`, A), `image` 24, `input` 129 (ime-5's methods, ime-6's kanji), `protocols` 43, `ttf` 25 (ime-6's words in the CJK font), `virtio` 32.
- **The rest:** `tools/lanes-check.py`, `tools/marker-check.py`, `tools/journal-check.py`. `ready-check --full` is not run here: the runner runs it before the batch's test64 (the coordinator's word).
- **The night's boot tests** (`desktop.md`'s table):
  - `browse64-test`, `video64-test`, `paint64-test`, `chooser64-test`, `chooser-view64-test`, `chooser-media64-test`;
  - `gui64-test` and `aarch64-gui-test` (`clock`, `calendar`, ime-5's and ime-6's steps), `screen64-test`;
  - `edit64-test` (the settings window, `greet`), `languages64-test`, `aarch64-touch-test` (touch-2).

## Merged forward (2026-12-12)

`night-b2` was moved: its FP self-test fix (TheKernel 7a6f2cb), then `main` merged in, with batches 1 and 3 and the test disks' sizes worked out (TheKernel d239df3, TheTaaJ bb57b828). This batch was built on the old `night-b2`, so `night-b8`, already merged forward, was merged into it, in both repositories (a fast-forward push, nothing forced). It merged with no conflict.

---

## 611 · Which display controller, and what the firmware left it (gfx-intel-1: K217's first step)

[The entry](journal/611-gfx-intel-1.md)

`make kernel64-test` runs the new host tests; `boot64-test`'s log has the `[gpu]` line (nothing checks it: it is information).

---

## 612 · The screen's mode changed: QEMU's standard VGA (gfx-bochs-1: K217's first modesetting driver)

[The entry](journal/612-gfx-bochs-1.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- Host tests: `bochs` (3: the firmware's mode read and another set, off first and on last; sizes refused with nothing written; a device that is not DISPI, an old one that does not say its memory, one that ignores the writes; `parse_size`); `devices` (5, the VGA and bochs-display now driven, two GPUs taken); `servicefile` (11).
- `cargo check --release` of `init`, `bochs`, `mode` for x86-64 and AArch64: clean.
- Boot: `make mode64-test` (new; KVM, under the test lock), run four times to find bugs 3-5 below. On the last run every log check passed:
  - `[bochs] QEMU's VGA, 16 MiB: the firmware's 1024x768 kept until another is asked`;
  - the modes listed, the current first: `1024x768 640x480 800x600 1280x720 1280x800 1280x1024 1600x900 1920x1080 2560x1440`;
  - `[bochs] the screen is now 800x600`, init's line, `[init] display stopped for the new screen - starting it again`, `[display] painted the 800x600 screen`;
  - the same for 1280x800, larger than the firmware's screen;
  - `801x600: refused`;
  - the shell answering after it all.
  The saved screens are 800x600 and 1280x800, with 85 colours each. That run then failed only at the screens' check (bug 5). The fixed check passes on that run's two pictures. A fifth run, with the see: texts made exact and the check fixed, passed: `mode: 1024x768 at boot, then 800x600, then 1280x800; 801x600 refused` and `mode64-test passed`. Then `make boot64-test screen64-test` passed, with the driver now started on every standard-VGA boot.

---

## 613 · The first Wi-Fi card's driver: which chip, its firmware, and how its frames reach `wifi` (wifi-card-1: K218's driver half, design only)

[The entry](journal/613-wifi-card-1.md)

Nothing to test: a design note.

---

## 614 · An AML interpreter: the firmware's tables read into a namespace, its methods run with a budget (acpi-aml-1)

[The entry](journal/614-acpi-aml-1.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- Host tests (13), each built with a small AML assembler in the tests:
  - loading names, scopes, devices and methods;
  - loops, branches, calls and arguments;
  - runaway firmware stopped by the budget and the depth;
  - fields through the host, with each update rule and access width;
  - PCI configuration regions addressed as their device;
  - buffers, packages, references and conversions;
  - `_OSI`;
  - devices reported and absent ones skipped;
  - resource templates of a PCI root and the ISA devices;
  - bad tables refused, with what came before kept;
  - QEMU's two DSDTs;
  - names printed and paths walked.
- `make` was not needed: no boot uses the crate yet.
- **No real PC's tables.** This machine has no `iasl`, and ACPICA's test tables are ASL source under Intel's dual licence (BSD or GPL-2.0, with their own terms), so I did not copy them in tonight. QEMU's are generated by GPL code and are only test input.

---

## 615 · The clock's rate: stated where the platform states it, measured well where it does not (tsc-1)

[The entry](journal/615-tsc-1.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- Host tests (`kernel64` library, `tscrate`, 4):
  - the old single window: ~300 ppm high with 3 µs lost to the ports, over 1000 ppm with a little delay, as soak-1 saw;
  - the new method with windows delayed by up to 1 ms: within 1 ppm, and under 60 ppm when every window was delayed a little;
  - the APIC timer measured against a known TSC;
  - CPUID 0x15 read for Raptor Lake (38.4 MHz × 76 = 2918.4 MHz) and for Skylake (leaf 0x16).
- `cargo check --release` of the kernel: clean.
- **soak-1's own measure, before and after** (`make soak64 SOAK_MINUTES=3`, KVM, this PC: an i7-13620H whose TSC the host states as 2918.400 MHz). Both runs used soak-1 with the kernel merged locally for the second; that merge was not pushed.

  | | rate at boot | vs the host's TSC | drift column (63 s, 123 s, 181 s) |
  |---|---|---|---|
  | before (soak-1) | 2920185200 Hz | +612 ppm | -569, -599, -611 |
  | after (tsc-1) | 2918654870 Hz | +87 ppm | -59, -92, -82 |

  The error is seven times smaller, and the drift column follows the rate as soak-1 found. This KVM does not pass CPUID 0x15 to the guest under the repository's `-cpu`, so the PIT path was the one used. Where a source states the rate it is exact.
- Boot: `make boot64-test smp64-test` (KVM, under the test lock) passed, with the new check. The three boots measured 2918534071, 2918812667 and 2918852267 Hz: +46, +141 and +155 ppm from the host's 2918.4 MHz. Before this change, soak-1 measured 270 ppm high at best.

---

## 616 · The clock's rate: kvmclock's scale under KVM, refined against the CMOS clock elsewhere (tsc-2)

[The entry](journal/616-tsc-2.md)

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- Host tests: `kvmclock_rate` (this PC's 2918.4 MHz scale, a slow TSC, nonsense scales, offered only by KVM with the bit) and `rate_from_cmos_edges`. Together with tsc-1's tests, the `tscrate` and `hypervisor` tests (9) pass.
- **soak-1's measure** (`make soak64 SOAK_MINUTES=3`, KVM, this PC, host TSC 2918.400 MHz). Each run used soak-1 with this kernel merged locally; the merge was not pushed. "Refined" is the same run with QEMU given `-cpu qemu64,kvmclock=off` by a wrapper for the run only, so that the PIT path and its refinement were used.

  | | rate | vs the host's TSC | drift column (64 s, 124 s, 182 s) |
  |---|---|---|---|
  | before tsc-1 | 2920185200 Hz | +612 ppm | -569, -599, -611 |
  | tsc-1 | 2918654870 Hz | +87 ppm | -59, -92, -82 |
  | tsc-2, kvmclock | 2918400000 Hz | 0 ppm | +49, -30, -19 |
  | tsc-2, refined (PIT -35 ppm) | 2918382284 Hz | -6 ppm | +78, +7, +25 |

  The rate is now exact under KVM, and within 10 ppm where it is refined. The drift column no longer follows the rate: it moves by ±50-80 ppm around zero from sample to sample. That is the soak's own resolution (the guest's time is read through the shell), not the clock's.
- Boots: `make boot64-test smp64-test` (KVM) passed, with `TSC 2918400000 Hz: stated by KVM (kvmclock's scale) ...; the PIT measured ... (+70 ppm)`.
- TCG (The-Jat's way): `make boot64-test TAAJ_ACCEL=tcg` (which runs `smp64-test` first) passed after bugs 2-4 below. Under TCG there is no kvmclock, so the PIT path and the refiner run: `[clock] the TSC's rate refined against the CMOS clock over 5 s: 2918387177 Hz, to within 1 ppm; the PIT's was +35 ppm`. One edge was retried, so the span was 5 s.
- KVM again after those fixes: `make boot64-test` (with `smp64-test`) passed.
- The soak runs above were taken before the thread was moved and kept (bugs 2 and 3). Those changes do not touch the measurement.

---

## 617 · The PIT's windows that a stopped vCPU spoilt, seen and set aside (tsc-3)

[The entry](journal/617-tsc-3.md)

Copied from this entry's "Boot tests: for the night" above, so that `docs/testing-notes.md` has it:

The user's rule for the day (2026-12-04): develop only, tests at night. Done before the rule was given, on this branch's state *before* the longest-gap rule:

- `make boot64-test smp64-test` (KVM): passed.
- `make boot64-test TAAJ_ACCEL=tcg`: passed. Under TCG, 2 to 8 long windows of 8 came clean. The CMOS clock refined the rate from +300 ppm to 2918398033 Hz.

For the night, on this branch as pushed:

1. `make boot64-test smp64-test` and `make boot64-test TAAJ_ACCEL=tcg`. These are the first boots with the longest-gap rule.
2. **The under-load remeasure:** `tools/boot-timeline.py build/image64.iso --accel kvm --until "[irq] the interrupt controller"`, 10 boots, with one busy loop per host CPU at nice 19. Wanted: every boot's PIT within ±500 ppm of kvmclock, and the "kept" counts. The longest-gap rule should bring tsc-3's +918 down. If it does not, the rule is wrong: set it aside and write why.
3. The same 10 boots on a quiet host, for the spread.

Host tests: `tscrate` and `hypervisor`, 10, passed. The kernel builds.

---

## 618 · Kernel lines no longer wait for the serial port (console-fast-1)

[The entry](journal/618-console-fast-1.md)

Copied from this entry's "How I checked it" and "Tests" above, so that `docs/testing-notes.md` has it:

KVM, this PC, three boots each, `tools/boot-timeline.py build/image64.iso --accel kvm`, under the test lock. The "before" numbers come from the same selftest with the fix set aside.

| | a kernel line, on its own | behind 2 KiB queued | polled (72 bytes) | boot to `[shell] ready` |
|---|---|---|---|---|
| before | 917, 886, 897 µs | 847, 880, 871 µs | 1024, 1021, 1061 µs | 6.25, 6.17, 6.26 s |
| after | 0, 21, 44 µs | 0, 0, 0 µs | 710, 963, 1273 µs | 6.22, 6.23, 6.25 s |

Notes on the numbers:

- **The caller's cost** fell from ~0.9 ms to under 50 µs. The remaining tens of µs are waits for the console lock while the interrupt, on another CPU, fills the FIFO (up to 16 `out`s).
- **Behind a queue**, a line costs its caller nothing. The first measurement, with interrupts left on, saw 24 ms once: the polled flush of the queue.
- **Boot time is unchanged.** The bytes still cost the same once written; they are written by the interrupt instead of the caller.
- **The polled path** is noisy and about as before: one status read per FIFO instead of per byte did not show.
- Regression tests: see "Tests" below.

- KVM, under the test lock: `make boot64-test smp64-test fault64-test crash64-test log64-test` passed. `crash64-test` is the panic's last words, found in the next boot's log. `fault64-test` is every fault's report on the serial port and the screen.
- TCG, as The-Jat runs: `make boot64-test TAAJ_ACCEL=tcg` passed.

---

## 619 · USB 3's debug port: the xHCI Debug Capability, host-tested (dbc-1: K226's first part)

[The entry](journal/619-dbc-1.md)

`usb`'s host tests (`kernel64-test`) include `tests/dbc.rs`; there is no boot test for the DbC.

---

## 620 · The SD card reader: SDHCI, and an SD card as a disk (devices-sd-1: K220's first part)

[The entry](journal/620-devices-sd-1.md)

`sdhci64-test`: one BIOS PC with `-device sdhci-pci -device sd-card`, a 4096-block (16 MiB) test disk - QEMU refuses a card whose size is not a power of two.

---

## 621 · devices-sd-2: eMMC behind the SD host controller (K220)

[The entry](journal/621-devices-sd-2.md)

Host tests, done: `sdhci` 20 (8 new), `cargo check --bins` for both CPUs. Boot test, for the next night: `make sdhci64-test` (the SD card boot as before, then the eMMC boot).

---

## 622 · The night's batch 10, built (night-b10)

[The entry](journal/622-night-b10.md)

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors, no warnings. The host tests: 503 pass. `abi`: 77 pass.
- **`user`:** checked for x86-64, AArch64 and RISC-V: no errors, no warnings (init's `named` of 115 among them).
- **`libc`:** checked for x86-64, AArch64 and RISC-V.
- **Host tests:**
  - `aml` 13 pass. One warning, acpi-aml-1's own unused import in its tests.
  - `bochs` 3, `devices` 5, `sdhci` 20, `servicefile` 13.
  - `usb` 43 pass. Its two warnings are in test code from 2026-11-25 and -27, not this batch's.
- **The rest:** `tools/lanes-check.py`, `tools/marker-check.py`, `tools/journal-check.py`. `ready-check --full` is not run here: the runner runs it before the batch's test64 (the coordinator's word).
- **The night's boot tests** (order.md):
  - `boot64-test` (the `[gpu]` line, the TSC's rate), `mode64-test` (new), `screen64-test`, `gui64-test`;
  - `discard64-test`, `smp64-test` (under KVM and TCG for the TSC);
  - `fault64-test`, `crash64-test`, `log64-test` (console-fast-1);
  - `kernel64-test` (`aml`, `dbc`), `usb64-test`, `sdhci64-test`.

---

## 623 · VT-d interrupt remapping, per unit: a device raises only its own interrupts (K27)

[The entry](journal/623-vtd-ir-2.md)

Copied from this entry's "How I checked it" and "Boot tests: for the night", so that `docs/testing-notes.md` has it. The day's rule: develop only, tests at night - no boot of this branch has run.

Host tests and builds, done:

- `cargo test --lib --target x86_64-unknown-linux-gnu` in `kernel/kernel64`: 360 passed (several fake units: assignment, all-or-none refusals, the switch rolled back; the DMAR's I/O APIC scope and flag, IRTE with SVT 01 and 10, remappable MSI and RTE, queue descriptors, interrupt faults, the bridge alias walk).
- `cargo check --release` of the kernel for x86_64 and AArch64: no errors, no warnings.
- `bash -n` on `iommu-test.sh`.

For the night, on this branch as pushed:

1. `make iommu64-test`: the remapping line on the VT-d runs; everything as before; no interrupt refused.
2. `make iommu64-amd-test`: unchanged.
3. `make intremap64-test` (new): boot64-uefi's checks, the bridge boot (SVT 10), 20, 2 and 1 CPUs; nothing refused.
4. `make boot64-test`, `smp64-test`: unchanged.

---

## 624 · AMD-Vi interrupt remapping (K27)

[The entry](journal/624-amdvi-ir-1.md)

Host tests and builds, done: `cargo test --lib` in `kernel/kernel64`, 362 passed (2 new: the IVHD's I/O APIC entries; the DTE word, IRTE, message, invalidation command, the interrupt fault and the source's ID); `cargo check --release` of the kernel for x86_64 and AArch64, clean; `bash -n` on `iommu-test.sh`; QEMU starts with `amd-iommu,intremap=on` and `kernel-irqchip=split` (TCG and KVM).

For the night, on this branch as pushed:

1. `make iommu64-amd-test`: the "tables set up; not confirmed" line, no "remapping on"; everything as before; no interrupt refused.
2. `make iommu64-test`, `intremap64-test`: as on `vtd-ir-2`.
3. `make boot64-test`, `smp64-test`: unchanged.

---

## 625 · The SD card's ADMA2 at the client's memory (sdhci-k80-1)

[The entry](journal/625-sdhci-k80-1.md)

The night's tests, after this branch is merged (after `devices-sd-2` and `iommu-4`):

- `iommu64-test`, its new SD boot (`build/iommu64.log.sdhci`):
  - `[sdhci] SD host controller 2.00 at ...: card ..., ADMA2`;
  - `[block] clients' memory mapped for the device through the IOMMU (K80): no copies`;
  - `disk check`, `wc long` and the copy written and read back;
  - edu's checks, and no refused DMA but edu's.
- `sdhci64-test`: no IOMMU there, so `serve` copies as before; the SD and eMMC boots pass unchanged.

QEMU's SD controller has ADMA2 and no 64-bit ADMA, so the PIO fallback and the address limits are host-tested only.

---

## 626 · Bluetooth's HCI over USB: commands, events, a controller started, devices found (bt-1: K219's first step)

[The entry](journal/626-bt-1.md)

`bluetooth`'s host tests are part of `kernel64-test`; there is no boot test.

---

## 627 · Bluetooth radios driven: usbbt, the usb bus handing them over, L2CAP's basics (bt-2: K219's second step)

[The entry](journal/627-bt-2.md)

`usbbt` starts on every machine with a USB controller and waits; with no radio it says nothing. No boot test drives a radio (QEMU has none).

---

## 628 · Touchpads over I2C and webcams, read on the host (devices-input-1: the rest of K220)

[The entry](journal/628-devices-input-1.md)

Host tests only: `make kernel64-test` runs `hid`'s and `usb`'s. No boot test can see any of it (QEMU has none of these devices). Merge note: `bt-1` adds `bluetooth` on the same lines of `BIGENDIAN_WHOLE` and `tools/coverage.py` - whichever merges second takes both names.

---

## 629 · usbserial-1: USB serial adapters, a class driver of their own (K78's classes)

[The entry](journal/629-usbserial-1.md)

Host tests, done: `cargo test` in `usb`, 47 passed; `servicefile` 11; `cargo check --release --bins` for both CPUs; the kernel's `cargo check` for both. Boot test, for the next night: `make usb64-test` (the PC boot's adapter, `$LOG.usbserial`). Not run: development only on 2026-12-10.

---

## 630 · usb-hid-report-1: USB HID devices beyond the boot protocol - tablets, touchscreens, report-protocol mice (K78's classes)

[The entry](journal/630-usb-hid-report-1.md)

Host tests, done: `hid` 10, `usb` 52, the fuzz target 120 s with no crash, `cargo check --bins` for both CPUs. Boot test, for the next night: `make usb64-test` (q35's tablet behind the hub, the PC's smart card reader).

---

## 631 · USB selective suspend, step 1: the bus suspends root ports whose device nobody drives, when power's policy allows (usb-suspend-1: K83)

[The entry](journal/631-usb-suspend-1.md)

If a device that should work is reported `suspended`, it was not driven. Look for its `not driven` line just before. Unplugging and plugging it back wakes it.

---

## 632 · USB selective suspend behind hubs (hub-suspend-1: K83)

[The entry](journal/632-hub-suspend-1.md)

A resume reported by the hub makes the device idle again, and it is suspended again after the policy's idle time. A device that wakes and stays awake without the hub saying so stays marked as suspended until it is unplugged; that is harmless, because nothing drives it.

---

## 633 · usbnet-1: USB network adapters (CDC-ECM), served as a network card

[The entry](journal/633-usbnet-1.md)

Host tests, done: `usb` 70 (12 new for usbnet-1, two of them fuzzing), `cargo check --bins` for both CPUs, the kernel's check for both. Boot test, for the next night: `make usb64-test`, q35's usb-net behind the hub (port 2.3), handed to usbnet and served as nic.usb.

---

## 634 · usbnet-2: phone tethering over USB - CDC-NCM, its blocks checked whole

[The entry](journal/634-usbnet-2.md)

Host tests, done: `usb` 81 (11 new NCM tests, fuzzing included), the class protocol's, `fuzz/usb_net` for 120 s, `cargo check --bins` for both CPUs. Boot test, for the next night: `make usb64-test` (usb-net still taken as ECM; no QEMU NCM device).

---

## 635 · usbnet-3: RNDIS, the last choice, on an allow-list

[The entry](journal/635-usbnet-3.md)

Host tests, done: `usb` 92 (11 new RNDIS tests, fuzzing included), the class protocol's, `fuzz/usb_net` for 120 s with RNDIS cases, `cargo check --bins` for both CPUs. Boot test, for the next night: `make usb64-test` (usb-net still ECM; RNDIS is never spoken to while ECM is offered).

---

## 636 · bt-3: Bluetooth split in two - usbbt the transport, btd the host; ACL data over USB

[The entry](journal/636-bt-3.md)

- `usbbt` and `btd` start on every machine with a USB controller and wait. With no radio (QEMU has none), they say nothing.
- Night check: `usb64-test` and `stick64-test`. init's log should name `usbbt` and `btd` among the started services; both should answer pings for the whole test and stop in order at `poweroff`. This also boots usb's description message with two links (usbnet's and usbbt's).
- AArch64: `btd` and `usbbt` are in its program table too. Its USB tests (`aarch64-usb-test` where run) should show the same.
- If `[usbbt] no link to btd` appears, init's service files are older than the program.

---

## 637 · bt-4: L2CAP's state machines in btd, the host's defaults, the `bluetooth` protocol and `bt`

[The entry](journal/637-bt-4.md)

- `btd` now takes requests on "bluetooth". With no radio (QEMU has none), `bt radios` and `bt scan` say "no Bluetooth radio is plugged in", and `bt list` says "no devices found". This is a quick check that btd answers, on any machine with a USB controller: run them in the shell during `usb64-test` or by hand.
- Night check: `usb64-test` and `stick64-test`. init's log should name `btd` among the started services, answering pings throughout and stopping in order at `poweroff`. A `bt` in the shell should answer within a second.
- `[btd] started without "bluetooth"` means init and the service files are older than the program.

---

## 638 · bt-sdp-1: SDP read strictly - a classic HID device's record, and a fuzz target

[The entry](journal/638-bt-sdp-1.md)

- Host-only: `cd bluetooth && cargo test` and `tools/fuzz.sh run 60 bt_sdp`. No boot test changes. Nothing on the system uses `bluetooth::sdp` yet.

---

## 639 · bt-adv-1: what a search finds - bounded, discoverable only, names safe to show, kinds named

[The entry](journal/639-bt-adv-1.md)

- Host-only: `cd bluetooth && cargo test` and `tools/fuzz.sh run 60 bt_adv`.
- On a machine with a radio, `bt scan` lists devices as `ADDRESS LE|LE random|classic RSSI dBm "NAME" (KIND)`. A name with odd characters shows `?` in their place.

---

## 640 · usb-disk-1: sticks besides the system disk, served as disks of their own (K78's rest)

[The entry](journal/640-usb-disk-1.md)

Host tests and builds, done: `cargo test` in `registry` 25 passed (2 new: Withdraw), `protocols` 41, `servicefile` 11; `idl check`; `cargo test` in `usb`, 40 passed (part 6: 1 new); `cargo check --release --bins` for both CPUs (new: the names table, including a stick pulled out and put back; the system stick by identity; the unit serial number read); `cargo check --release --bin usbstorage` for x86_64 and AArch64, clean; `bash -n` on `usb-test.sh`.

For the next night test, on this branch as pushed:

1. `make usb64-test`: two sticks named, neither the system's; the sole stick the system's and not named; the `hotstick` boot - named, pulled out and withdrawn, named again, nothing stopped.
2. `make stick64-test`: as before.

---

## 641 · usb-touch-1: USB touchscreens, their fingers to the display as Touch frames (K232)

[The entry](journal/641-usb-touch-1.md)

Host tests, done: `hid` 13 (3 new; the fuzz loop covers the touchscreen reader and `Frames`), `cargo check --bins` for both CPUs. Boot test, for the next night: `make usb64-test`, to see that the tablet is still `positions from` (unchanged path). QEMU has no USB touchscreen.

---

## 642 · usb-disk-2: the system's stick by what is written on it - the boot disk's identity in BootInfo (K78, part 4)

[The entry](journal/642-usb-disk-2.md)

Host tests, done: stage 2's (286 checks), mkiso's (13), usb's (41), servicefile's (11); the builds above.

For the next night test, on this branch as pushed, after `crash-rec-2` and `usb-disk-1`:

1. `make stick64-test`: on both the BIOS and the UEFI boots from the stick, `boot disk MBR signature 0x...` is the stick image's own signature; usbstorage logs the same; and the stick is the system's disk "as it bears the boot disk's identity".
2. `make usb64-test`: unchanged from `usb-disk-1`. Its machines boot from a CD, so the boot disk is not known and the identity rule is used.
3. `make stage2-test`: the boot disk checks with the real ISO.
4. Every boot test, since BootInfo grew (200 bytes) and init has one more kept page and named handle.
5. The AArch64 UEFI boots (`aarch64-uefi-test`, `aarch64-menu-test`): unchanged. Their ESP is a FAT file system on the whole virtio disk, with no partition table, so the firmware's path has no hard drive node and no `taaj,boot-disk` is put. No test boots AArch64 from a partitioned disk yet. What a later test night needs to cover it:
   - **The image:** a GPT disk, its ESP a partition of it, with a random disk GUID (`sgdisk -n 1:2048:+8M -t 1:ef00 -G`, or mkiso's hybrid with the ESP appended, which gives an MBR signature). The ESP holds today's files: `EFI/BOOT/BOOTAA64.EFI`, `kernel/Image` and its `.sig`. It is attached as today's whole-disk ESP is (`virtio-blk-pci`), or as a `usb-storage` stick on QEMU's `qemu-xhci` to exercise usbstorage's choice.
   - **The checks:** the loader's AAVMF path then ends in a hard-drive node with signature type 2. The kernel logs `boot disk GPT disk <the GUID's bytes>`, which the test reads back from the image's GPT header (bytes 568-583 of the disk: LBA 1, offset 56). As a stick, usbstorage logs the same identity and "the system's disk (it bears the boot disk's identity)".
   - **Where:** a third boot in `aarch64-uefi-test.sh`, or a `stick-test.sh` variant for AArch64. Both are boot-lane files of this machine.

---

## 643 · usb-volid-1: the system's stick known by its TaajFS volume id (K78)

[The entry](journal/643-usb-volid-1.md)

Host tests, done: stage 2's (325 checks), the kernel's `bootinfo`, `usb`'s 45, and `volume-id.py` by hand. Boot tests, for the night:
- `make stick64-test`: until `volid-1` merges, the stick has no id and is chosen by its MBR signature as before. After it, the BIOS machine is chosen by the volume id.
- `make usb64-test`: the record's new bytes; usbstorage's choice with no id.

---

## 644 · USB sticks at /mnt as they come and go (mnt-usb-1)

[The entry](journal/644-mnt-usb-1.md)

- Automated: `make mntusb64-test` (a USB stick shown under `/mnt`, read and written, pulled out, another put in), and `cd fileserver && cargo test mounts`.
- By hand: `make run64` with a FAT stick (`-device usb-storage`), then `ls /mnt` and `cat` a file under `/mnt/usb`; pull the stick, and the same `cat` says "nothing in the drive".

---

## 645 · FAT's names are one name in any case, past ASCII too (fat-case-1)

[The entry](journal/645-fat-case-1.md)

- `cd fat && cargo test`, `cd fileserver && cargo test`.
- `make fatcheck`: the "names in other letters" step needs mtools with UTF-8 names (any recent one).
- To write the table again: the commands in `tools/upcase-table.py`'s header (mkntfs and ntfscat, from ntfs-3g).

---

## 646 · An unclean ext4, read through its journal in memory (ext4-2)

[The entry](journal/646-ext4-2.md)

- `cd ext4 && cargo test`: the unclean-volume tests need e2fsprogs 1.43 or later (debugfs's `jo`/`jw`); without, they say so and pass.
- `make ext4check`: the unclean step is skipped with a line if debugfs lacks `jo`.
- `make mnt64-test` (and `aarch64-mnt-test`): the second ext4 boot, "an unclean ext4".

---

## 647 · Two blockers for TheJat-WSL's net-usb-1 and the usb batch (usbnet-fix-1)

[The entry](journal/647-usbnet-fix-1.md)

Boots, under the test lock (`flock /tmp/taaj-test64.lock nice -19`), one at a time, during the test night of 2026-12-11:

- **`usb64-test` on this branch: passed**, where `usbnet-1` failed. The adapter's stream (`build/usb-64.usbserial`):
  - starts with "[usbserial] TheTaaJ's system log follows";
  - then has the whole boot log from the kernel's first selftest line on, 16,253 bytes, with no `[lost` note;
  - includes usb's "[usb] port 15: a serial adapter (0403:6001, full speed) - to usbserial".
- **`net-usb64-test NET_USB_ONLY=yes`: passed.** This ran in a throwaway tree: TheJat-WSL's `net-usb-1` (5a3a21828, TheKernel 7cad20f) with this branch merged in. The only conflicts were the who-does-what rows and the kernel pointer; the kernel merged cleanly.
  - The adapter alone: "[net] no network card's driver: waiting for a USB adapter (nic.usb)", then 10.0.2.15 by DHCP, then TCP; after a swap, 10.0.2.16 and TCP again.
  - Beside a virtio card: net on the card as before.
  - So `NET_USB_ONLY=yes` can become that test's default once both are merged (TheJat-WSL's call).

The night, after merging (under `net-usb-1`, on `usbnet-1`): `usb64-test`, `net-usb64-test` (both runs), and the boots that start net with a card or without one (`boot64-test`, `net64-test`), which should be unchanged.

---

## 648 · A USB network adapter that comes and goes (net-usb-1)

[The entry](journal/648-net-usb-1.md)

Start: `make run64 RUN_NET="-device qemu-xhci,id=nx -netdev user,id=u0 -device usb-net,bus=nx.0,netdev=u0"` - a USB adapter in place of the card.

| Type | You should see |
|---|---|
| (the boot log, the adapter the only card) | `[net] no network card's driver: waiting for a USB adapter (nic.usb)`, then `[net] a USB adapter 52:54:...`, `[net] the USB adapter 52:54:... is 10.0.2.15/24, ...` |
| `cnet send 10.0.2.2 PORT hello` (with a host listening) | the line back |

---

## 649 · Short names past ASCII in code page 437 (fat-short-1)

[The entry](journal/649-fat-short-1.md)

- `cd fat && cargo test`: `the_code_page_is_python_s_cp437` needs python3, or says so and passes.
- `make fatcheck`: the 437 step writes its own `MTOOLSRC` (`default_codepage=437`); mtools' default, 850, would show other characters for some bytes.

---

## 650 · NTFS written: files changed, grown, cut, made and removed (ntfs-2)

[The entry](journal/650-ntfs-2.md)

- `cd ntfs && cargo test` and `cd fileserver && cargo test`: need mkntfs, ntfs-3g, ntfsinfo, ntfsfix and FUSE (`/dev/fuse`, no root); without them each test says so and passes.
- `make mnt64-test` (and `aarch64-mnt-test`): the NTFS step now writes, and checks the disk with ntfsfix and ntfs-3g afterwards.

---

## 651 · NTFS directories as B+ trees: splits, merges, directories, renames (ntfs-3)

[The entry](journal/651-ntfs-3.md)

- `cd ntfs && cargo test`: needs mkntfs, ntfs-3g, ntfsinfo, ntfsfix and FUSE; without them each test says so and passes. `tests/tree.rs` takes about a minute (the cut test mounts each cut volume in ntfs-3g).
- `make mnt64-test` (and `aarch64-mnt-test`): the NTFS step makes, moves and removes directories and files, and checks the disk after with ntfsfix and ntfs-3g.

---

## 652 · NTFS names one at a time, trees that shrink, big directories (ntfs-4)

[The entry](journal/652-ntfs-4.md)

- **`cd ntfs && cargo test`:** needs mkntfs, ntfs-3g, ntfsinfo, ntfsfix and FUSE; without them each test says so and passes. `tests/tree.rs` takes about 2 minutes. The cut tests mount every cut volume in ntfs-3g, and the big directory's cuts each copy a 32 MiB image.
- **`make mnt64-test`** (and `aarch64-mnt-test`): the NTFS step also removes a hard link and renames a file by its DOS name. The host checks link counts with `stat -c %h` on the ntfs-3g mount.

---

## 653 · The night's batch 11, built (night-b11)

[The entry](journal/653-night-b11.md)

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors, no warnings. The host tests: 519 pass. `abi`: 77 pass.
- **`user`:** checked for x86-64, AArch64 and RISC-V: no errors, no warnings (init's `named` of 137 and `WATCHED_OWN` 7 among them).
- **`libc`:** checked for x86-64, AArch64 and RISC-V: no errors, no warnings.
- **IDL:** `make idl`, then `make idl-check` passes.
- **Host tests:**
  - `usb` 110, `bluetooth` 46, `hid` 13, `input` 129, `virtio` 32, `registry` 25;
  - `fat` 50, `ext4` 13, `ntfs` 17, `fileserver` 166, `protocols` 44;
  - `devices` 6, `sdhci` 22, `servicefile` 14, `net` 149.
  - Warnings: `usb`'s two are in test code from 2026-11-25 and -27, as on night-b10. `net`'s one is net-usb-1's own (`let mut answer` in `stack.rs`'s tests, a `mut` not needed), left as it is.
- **The rest:** `tools/lanes-check.py`, `tools/marker-check.py`, `tools/journal-check.py`. `ready-check --full` is not run here: the runner runs it before the batch's test64 (the coordinator's word).
- **The night's boot tests** (order.md):
  - `usb64-test` (the two sticks named, the lone stick as the system's disk, the serial, tablet and network adapters, a stick pulled out, 16 MiB sticks);
  - `boot64-test`, `boot64-uefi-test` (the boot disk and volume id from both loaders), `smp64-test` (the interrupt remapping);
  - `net64-test` (net-usb-1's cards coming and going), `files64-test`, the file system tests (FAT, ext4, NTFS), `sdhci64-test`, `kernel64-test`.

---

## 654 · The screen off when idle; the CPU's temperature (power-1: K244, K243)

[The entry](journal/654-power-1.md)

No test asserts the blanking yet (see above). `temp` prints `temp: no temperature sensor ...` in QEMU and under KVM, and the kernel logs `[thermal] no temperature sensor this kernel can read (CPUID leaf 6, Intel only)` at boot on x86_64. The display logs `[display] the screen goes off after 10 minutes without a key or the pointer` at start. Host tests: `gui`'s `idle`, `kernel64`'s `thermal`.

---

## 655 · Power profiles and measuring power (power-2: K246, K247)

[The entry](journal/655-power-2.md)

`top64-test` now also checks `energy` and `profile`. Under QEMU and KVM the energy line always says "no energy counters: a virtual machine" (the CPUID hypervisor bit): RAPL is only measured on real hardware - there, `energy` gives watts and `top` the package's line.

---

## 656 · Hibernation's first step: an image of memory written, sealed and checked on the next boot (power-3: K245)

[The entry](journal/656-power-3.md)

`hibernate64-test`: two boots, about two minutes; it writes as much as the machine uses (about 34 MiB) to its own 256 MiB test disk in `build/`. `hibernate` refuses any disk without `hibernate-test` on it.

---

## 657 · Hibernation resumes (power-4: K245's second half)

[The entry](journal/657-power-4.md)

`hibernate64-test` is now four boots, about five minutes under KVM. Boot 3 waits for `hibernate: resumed` (`see~~`), then types into the resumed shell.

---

## 658 · After a resume, the drivers start again (power-5: K245)

[The entry](journal/658-power-5.md)

`hibernate64-test` boot 3 also writes and reads a file after the resume (about 10 s more), and boot 4 reads it.

---

## 659 · The firmware's thermal zones (thermal-1: K243)

[The entry](journal/659-thermal-1.md)

`thermal64-test` (new, in `TEST64_PARTS` after `aarch64-top-test`): two short BIOS boots with a fake SSDT through `-acpitable`. It needs `python3` on the host (already needed by other tools). The ENERGY_INFO answer grew to 9 words, so `sysinfo`, `top` and `profile` were rechecked (see above).

---

## 660 · The battery and the AC adapter (battery-1: K17, K246)

[The entry](journal/660-battery-1.md)

`thermal64-test` has a third boot (about 30 s more), on a fake battery.

---

## 661 · The embedded controller (ec-1)

[The entry](journal/661-ec-1.md)

- `thermal64-test` has a fourth boot (about 30 s), with an EC declared and none there.
- The host tests of `devices` cover the protocol on a simulated EC (8 tests with the AML one).

---

## 662 · General-purpose events by the SCI (gpe-1)

[The entry](journal/662-gpe-1.md)

`thermal64-test` gains boot 5, about 30 s, with `SMP=2,maxcpus=4` and `SLOTS=2`.

---

## 663 · The lid switch (lid-1: K17's rest)

[The entry](journal/663-lid-1.md)

`thermal64-test` gains boot 6, about 70 s: the lid closes after about a minute, so `lid off` can be typed before it does.

---

## 664 · Suspend to RAM: ACPI S3 (suspend-1: K18)

[The entry](journal/664-suspend-1.md)

**Boot tests: for the night:**

1. `make suspend64-test` (new), with 2 boots, both SMP=1, `-global PIIX4_PM.disable_s3=0`:
   - **boot 1:** the shell's `suspend`; woken by `system_wakeup`. After the wake it checks that the shell answers, that `uptime` has gone on by at least the time asleep, that a file written before can be read, that a new file can be written and read, and that `ping 10.0.2.2` answers;
   - **boot 2:** a lid that closes after 10 readings, with the default setting (suspend). The close suspends the machine, the wake brings it back, and the shell answers.
2. `make thermal64-test`: boot 6's new text.
3. `make power64-test`, `make boot64-test`.
4. `make aarch64-power-test`: read `[psci] SYSTEM_SUSPEND: ...` in its log for the AArch64 answer.

**Risks to look at first tonight:**

- whether `-no-reboot` lets QEMU's wake through. QEMU's wake resets the machine without a reset request, so I expect it does;
- whether the restarted display driver draws, since S3 resets the VGA's mode registers. If it does not, the bochs VBE registers will need putting back (next step).

---

## 665 · Suspend with every CPU: the others parked and started again (suspend-2: K18)

[The entry](journal/665-suspend-2.md)

**Boot tests: for the night:**

1. `make suspend64-test`, now 3 boots:
   - boots 1 and 2 as in suspend-1, with one CPU;
   - **boot 3, with 4 CPUs:** `suspend`, then `system_wakeup`. It checks:
     - `[acpi] suspend: 3 of 3 other CPUs parked and started again`;
     - `uptime` reports 4 CPUs and has gone on by at least the time asleep;
     - `threadcheck` passes, with its threads on every CPU;
     - a file is written and read;
     - `ping 10.0.2.2` answers.
2. Also `make hibernate64-test`, because `hibernate_save`'s registers changed; plus `make smp64-test`, `make thread64-test` and `make power64-test`.

---

## 666 · Device power states (devpower-1: K83)

[The entry](journal/666-devpower-1.md)

**Boot tests: for the night:**

1. `make audio64-test`. It now waits for the driver's idle line first. Then it checks one of two outcomes: the card went to D3hot and the first beep woke it (both changes logged by the kernel), or it has no power management. Everything after that plays as before, byte for byte. Whether QEMU's `intel-hda` has the capability is one of the things the log will show.
2. `make suspend64-test` (S3 now puts the endpoints in D3hot), `make hibernate64-test`, `make power64-test`.

---

## 667 · Devices' ACPI power and wake around S3 (devpower-2: K83 with K18)

[The entry](journal/667-devpower-2.md)

**Boot tests: for the night:** `make suspend64-test`. Boot 1 now carries the device-power SSDT and checks:
- `[power] ACPI: 2 devices with power methods or a wake GPE; waking from S3 by GPE [d, e]`;
- `before the sleep, 2 device power methods run`;
- `2 of 2 wake GPEs enabled`;
- `after the wake, 2 device power methods run`.

---

## 668 · The shell's `battery`: the BATTERY request on power's protocol (battery-2: K17)

[The entry](journal/668-battery-2.md)

**Boot tests: for the night:** `make thermal64-test`. Boot 3, with a fake battery at 30000 of 45000 mWh discharging at 10000 mW and its adapter out, now types `battery` and checks `battery: 66%, discharging at 10000 mW, 3:00 left; on battery`.

---

## 669 · Power events for any program that asks (power-events-1: K159)

[The entry](journal/669-power-events-1.md)

If a boot's `powerwatch` line is missing:
- `powerwatch: no power.watch` means the shell was not given the name (look at `shell.service`'s `uses`, and the registry's list).
- `powerwatch: the power service closed the watch` means power restarted.
- No line at all on boot 3 means the batteries were never read: look for `[power] battery \_SB_.BAT0:` first.

---

## 670 · Programs waited for before a suspend, with a time limit (suspend-3: K158's other half)

[The entry](journal/670-suspend-3.md)

If suspend64-test's boot 1 fails at "power did not wait for the program that held", look for `[power] a watcher added`. If it is missing, `powerwatch` did not get `power.watch` (power-events-1's shell.service line). If boot 3's 2 s message is missing but the machine slept, power did not see the HOLD: read_holds runs only when a suspend comes, so the HOLD must be sent before it.

---

## 671 · The lid's action as a setting that lasts (lid-setting-1: K159's leftover)

[The entry](journal/671-lid-setting-1.md)

If `thermal64-test`'s boot 6 fails with "power did not read power.lid at its start", look for `[power] lid: no settings service` (the lookup failed: check power's handle 3 and the registry's `names.power`). Also look for `[init] power.service: ... not started` (the service file). If boot 7 fails but boot 6 passed, `/etc/settings` was not written before the switch-off: look for `[settings] could not write /etc/settings`.

---

## 672 · The power button's action as a setting, and settingsd watched again after a restart (power-setting-2)

[The entry](journal/672-power-setting-2.md)

If `thermal64-test`'s boot 5 fails at "power did not watch the restarted settingsd", look for `[power] settingsd has gone`. If that line is missing, power never saw the channel close: check that a closed peer wakes `object_wait_until` on a channel. If it is there but "is back" is not, the lookup of `settings` failed after the restart: check the registry's log. If the press with "nothing" switched the machine off, the change of `power.button` came after the press: the `see:` before it waits for power's own line, so look at the order in the log.

---

## 673 · The night's batch 12, built (night-b12)

[The entry](journal/673-night-b12.md)

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors, no warnings (after bug 5's fix). The host tests: 538 pass. `abi`: 77 pass.
- **`user`:** checked for x86-64, AArch64 and RISC-V: no errors, no warnings (init's `named` of 139, `WATCHED_OWN` 8).
- **`libc`:** checked for x86-64, AArch64 and RISC-V.
- **IDL:** `make idl`, then `make idl-check` passes.
- **Host tests:** `devices` 50, `gui` 260, `servicefile` 14, `protocols` 44, `fileserver` 166.
- **The rest:** `tools/lanes-check.py`, `tools/marker-check.py`, `tools/journal-check.py`. `ready-check --full` is not run here: the runner runs it before the batch's test64 (the coordinator's word).
- **The night's boot tests** (order.md and devices.md's table):
  - `thermal64-test`, `suspend64-test`, `power64-test`, `hibernate64-test`;
  - `screen64-test` (the screen off and on: K232's several scanouts, step 1), `top64-test`, `aarch64-power-test`, `audio64-test` (the card in D3hot);
  - `boot64-test`, `smp64-test`, and the RISC-V and LoongArch boots (bug 5).

## Merged forward (2026-12-12)

`night-b2` was moved: its FP self-test fix (TheKernel 7a6f2cb), then `main` merged in, with batches 1 and 3 and the test disks' sizes worked out (TheKernel d239df3, TheTaaJ bb57b828). This batch was built on the old `night-b2`, so `night-b11a`, already merged forward, was merged into it, in both repositories (a fast-forward push, nothing forced). It merged with no conflict.

---

## 674 · The processors' idle states read from the firmware (cst-1: K157's first step)

[The entry](journal/674-cst-1.md)

If `thermal64-test`'s boot 3 fails at "the processor's _CST was not read", look for `[power] C-states of \_SB_.CPX0: _CST could not be read (...)`. If the error is about a buffer in a package, the AML interpreter's package parsing is the cause; the host test has the same table. If the count line is missing, QEMU's DSDT had no processors in its namespace on that machine type: the check expects q35's ACPI0007 devices.

---

## 675 · The kernel takes the CPUs' idle states from the power service (idle-states-1: K157 step 2, our half)

[The entry](journal/675-idle-states-1.md)

Under TCG the table is always refused: there is no MONITOR. Under KVM it depends on the host's CPUID, and a host without ARAT or an invariant TSC refuses C2. Read the `[idle]` line first, then power's. If power says "no POWER right", `power.service` still has `grant system none`: the servicefile word and that line belong together.

---

## 676 · The processors' P-states read and said (pss-1: K157's P-states, first step)

[The entry](journal/676-pss-1.md)

If `thermal64-test` fails only on the P-state line, look at what power said for `\_SB_.CPX0`. "could not be read (_PPC: ...)" means the interpreter failed on the `_PPC` method. That is the one new AML feature used here; the host test covers it with the same table. If the C-state lines fail as well, the table didn't load: check `fake-ssdt.py --cst 1 --pss 1`'s output.

---

## 677 · The firmware's processor Notifys acted on, and the Notify list no longer grows (cpu-notify-1: K157)

[The entry](journal/677-cpu-notify-1.md)

If a boot shows `C-states: the firmware says they changed` repeating, the firmware is notifying in a loop. power acts on each one, and gpe-1's storm guard disables a GPE that fires too often. Look at which GPE or `_Qxx` ran before the line.

---

## 678 · P-states handed to the kernel: PERF_STATES, its checks, and power's side (pss-2: K157)

[The entry](journal/678-pss-2.md)

In QEMU, `[perf] a table refused: this CPU's speed is not set through IA32_PERF_CTL here` is expected, followed by power's `P-states: not handed over - the kernel cannot set this CPU's speed`. On a real Intel PC with HWP, expect `the CPU chooses its own speed (HWP) - _PSS not used`. Without HWP, expect `[perf] every CPU: ...`. Any other refusal there means the firmware's table disagrees with the CPU: the line names the entry.

---

## 679 · Device op POWER made 9 (devices-ops-renumber-power)

[The entry](journal/679-devices-ops-renumber-power.md)

- `audio64-test` (the card in D3hot and back) and `suspend64-test` must pass as before.
- An `InvalidArgument` from `device::power` means the kernel and `user` were built from different `abi`s.

---

## 680 · The hibernate key from the keyring: the image's version 3, and the lid's keyring run (hibernate-key-1: K245)

[The entry](journal/680-hibernate-key-1.md)

`hibernate check PASSPHRASE` on a keyring image says `sealed with the keyring's key, not a passphrase - it opens only after login`. That is expected, not a failure.

On the lid, `[init] the lid asks to hibernate: hibernate ended with code 1 - no image, staying on` with `hibernate: no key for the image: the keyring is locked` before it is the right answer while the ring is locked: nobody has logged in.

---

## 681 · keyd: the hibernation image's key on a channel of its own (keyd-hibernate-1: K245)

[The entry](journal/681-keyd-hibernate-1.md)

`[keyd] ready` is said as before. A keyd without handle 3 (an older keyd.service) answers no Hibernate at all, and `hibernate image --keyring` then fails to get a key: the lid suspends instead.

---

## 682 · USB selective suspend, power's side: the policy sent to the bus (power-usb-1: K83)

[The entry](journal/682-power-usb-1.md)

The `USB selective suspend` line is said once per power start. A bus that never says `selective suspend: devices nobody drives` did not get the policy: check `usb.service`'s `grant usb.power.rx receive`, which waits for TheJat-WSL's yes (mailbox 123).

---

## 683 · The file service holds a suspend until its data is safe (fs-suspend-1)

[The entry](journal/683-fs-suspend-1.md)

- `cd fileserver && cargo test power`.
- `make fs-suspend64-test`: fs's three lines, power's holders line, and, once the kernel resumes, the file read back after the wake.

---

## 684 · The night's batch 13, built (night-b13)

[The entry](journal/684-night-b13.md)

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors, no warnings (after bug 3's fix). The host tests: 549 pass. `abi`: 77 pass.
- **`user`:** checked for x86-64, AArch64 and RISC-V: no errors, no warnings (init's `named` 141; `fs` with `POWER` 6).
- **`libc`:** checked for x86-64, AArch64 and RISC-V.
- **IDL:** `make idl-check` passes.
- **Host tests:** `devices` 64, `servicefile` 15, `protocols` 44 (with `tests_keyring.rs`'s `Hibernate` arm), `fileserver` 169, `keyring` 15.
- **The rest:** `tools/lanes-check.py`, `tools/marker-check.py`, `tools/journal-check.py`. `ready-check --full` is not run here: the runner runs it before the batch's test64 (the coordinator's word).
- **The night's boot tests** (order.md):
  - `thermal64-test` under KVM and TCG; `hibernate64-test` (`--keyring`); `usb64-test`;
  - `fs-suspend64-test`, `suspend64-test`, `smallfiles64-test`, `scrub64-test` (step 10's wait);
  - the RISC-V and LoongArch boots (bug 3).

## Merged forward (2026-12-12)

`night-b2` was moved: its FP self-test fix (TheKernel 7a6f2cb), then `main` merged in, with batches 1 and 3 and the test disks' sizes worked out (TheKernel d239df3, TheTaaJ bb57b828). This batch was built on the old `night-b2`, so `night-b12`, already merged forward, was merged into it, in both repositories (a fast-forward push, nothing forced). It merged with no conflict.

---

## 685 · A call's switches taken apart: the scheduler entered, the next thread chosen, its address space loaded; 2 KiB less written per choice (sched-11, K254 with K251)

[The entry](journal/685-sched-11.md)

- `make ipcparts64-test`: "ipcparts64-test passed". In `build/ipcparts64.log.summary`, each switch has three rows: "-> the scheduler entered", "-> its thread chosen", and "-> its address space loaded".
- `make trace64-test`: passed; `trace -c` counts `chosen` events.

---

## 686 · A wait that need not wait answers at once, inside the scheduler's own wait (sched-12, K254 with TheJat-WSL's portwait-1)

[The entry](journal/686-sched-12.md)

- `make schedbench64-test`: "schedbench64-test passed". In the table, the row "a sleep already over: median/99%" reads about 1-2 µs under KVM, not about 20.

---

## 687 · An idle CPU never halts claimed (sched-13, K?-cpu2-idle)

[The entry](journal/687-sched-13.md)

- `make aarch64-test`: the four `smp4` boots and `smp8`/`smp20` pass ("threads ran on all N CPUs at once").
- `kernel/kernel64/scripts/smp4-repeat.sh IMAGE OUT 20`, before (`sched-12`) and after: the summary line "smp4-repeat: 20 boots: P passed, F with a CPU that ran no spinner (C CPUs in all), ...". After the fix, F should be 0.

---

## 688 · POSIX's real-time calls, and where a loaded wake-up's time goes (sched-8, K253, K252)

[The entry](journal/688-sched-8.md)

- `make schedbench64-test` (1, 2 and 4 CPUs): `schedbench: wake split, N busy: same CPU median N us, ...; other CPU median N us, ...; other CPU, none busy: median N us, ...` (skipped on one CPU), and `schedbench: realtime: FIFO and RR 1..99, EPERM above the ceiling, EINVAL out of range, SCHED_OTHER kept (K253)`; a table row "busy wake to the same CPU/another/another idle: median".
- `cd kernel/abi && cargo test`: `posix_realtime_priorities_map_onto_the_class`, `each_kernel_priority_reads_back_as_a_number_that_sets_it`.
- `make boot64-test`: `clib`'s "library: N checks, all passed" still includes SCHED_FIFO's EPERM and SCHED_OTHER read back.

---

## 689 · Where a thread switch's time goes (K254), and hyper-threads seen by the scheduler (K256's first step)

[The entry](journal/689-sched-9.md)

- `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu sched::` (in `kernel64-test`): `a_woken_thread_takes_a_whole_idle_core_before_a_busy_cores_sibling` and `without_hyper_threads_a_woken_thread_still_goes_back_where_it_ran`.
- `QEMU_ARGS="-smp 4,sockets=1,cores=2,threads=2" SCHEDBENCH_CPUS=4 SCHEDBENCH_CORES=2 make schedbench64-test`: the log says `[smp] topology: 4 CPUs on 2 cores`, and the test checks it.
- K254's table: `TAAJ_CPU=qemu64,+pcid` (or `host`, `host,-xsave`) `SCHEDBENCH_CPUS="1 2" make schedbench64-test` under KVM.

---

## 690 · Where CPUs sit: AArch64's cores, NUMA nodes from the SRAT, hybrid CPUs seen; the SMP self-test's patience (sched-10, K255/K256's next steps, K258 measured)

[The entry](journal/690-sched-10.md)

Copied from this entry's "How it was checked" above, so that `docs/testing-notes.md` has it:

Under the lock, on this branch. The first three passed before the machine restarted at ~23:32 UTC (their logs, in `/tmp`, were lost); the rest ran after it.

- **`make kernel64-test`** passed, with the scheduler's 66 tests (3 new: NUMA, energy saving; the hyper-thread two from `sched-9`) and `topology`'s 4.
- **`make smp64-test`** passed.
- **`make schedbench64-test`** (1, 2, 4 CPUs) passed.
- **Hyper-threads:** `QEMU_ARGS="-smp 4,sockets=1,cores=2,threads=2" SCHEDBENCH_CPUS=4 SCHEDBENCH_CORES=2` passed. Yield 361 ns, busy wake to the same CPU/another/another idle 5/33/95 us.
- **NUMA**, a new check (`SCHEDBENCH_NODES`), two nodes of 256 MiB with CPUs 0-1 and 2-3, passed. The kernel said `[smp] NUMA: 2 nodes, 4 of 4 CPUs placed (0 MiB on node 0, 255 MiB on node 0, 256 MiB on node 1)`. Yield 373 ns; wake-to-run 52/130/185 us.
- **16 CPUs** (`SCHEDBENCH_CPUS=16`, K258) passed:
  - yield 362 ns; hand-off 9868 ns;
  - wake-to-run 55/123/137 us;
  - arithmetic speed-up 3.96x on 4 threads and 5.01x on 8. The host was running other tests at the time;
  - four busy programs got 1997-1999 ms each of 2 s;
  - a wake with every CPU busy: median 22 us, worst 816 us.
- **`make aarch64-test`** passed, every boot. No self-test said it was slow.

---

## 691 · K228 step 0 can start: the tap device is ready on TheJat-WSL (a note in the work list)

[The entry](journal/691-k228-step0-note.md)

Documentation only: no tests. When step 0 runs, it runs at night on TheJat-WSL (QEMU with `-netdev tap,ifname=taaj0`, beside a Linux guest on the same card).

---

## 692 · The idle loop enters the power service's idle states (idle-loop-1, K157 step 2, the scheduler's half)

[The entry](journal/692-idle-loop-1.md)

Host tests in the day (boot tests run at night):
- `cargo test --lib` (kernel64, the host's triple): 375 passed, 5 of them new.
  - `idle::a_read_during_a_write_returns_none`.
  - `idle::try_read_never_sees_a_torn_table`: 200,000 reads against a writer alternating two tables.
  - `idle::the_deepest_state_that_fits_is_chosen`: a timer due now, a time shorter than C1's residency, the boundaries of C2 and C3, no timer, the latency cap, no table, and CPU 0's 10 ms.
  - `sched::a_request_just_after_the_arming_is_seen`: a model whose `arm` sets `reschedule` as another CPU would. The CPU chooses again and never halts.
  - `sched::reschedule_has_a_cache_line_of_its_own`.

  `an_idle_cpu_never_halts_claimed` (sched-13) still passes.
- `cargo check` of the kernel for x86_64 and AArch64: clean, apart from sched-13's own `set_energy_saving` warning.

**Boot tests for the night:**
- `thermal64-test` (Track C's boot 3, its fake `_CST` with C1 halt and C2 mwait 0x10) under KVM with `-cpu host`, once power sends the table (`idle-states-1`'s missing grant).
- `smp64-test`, `smp4-repeat.sh`, `protect64-test` (wake-ups between CPUs) and `schedbench64-test`: under TCG there is no MONITOR, so no table is taken and the idle loop halts as before. Under KVM `-cpu host`, with the table, mwait wake-ups.
- `aarch64-test`, `aarch64-smp-test`: unchanged (`wfi`).

---

## 693 · K252's loaded wake: the x2APIC when asked for, to compare at night (sched-14)

[The entry](journal/693-sched-14.md)

Host tests in the day (boot tests run at night):
- `cargo test --lib` (kernel64, the host's triple): 376 passed, 1 of them new. `smp::the_x2apic_when_asked_for_or_forced` covers the default (unchanged), asked for, the firmware's choice, a big id, asked for with no x2APIC (TCG), and big ids without one.
- `cargo check` of the kernel: x86_64 plain and `--features x2apic`, and AArch64. Clean, apart from sched-13's own `set_energy_saving` warning.

**Boot tests for the night:**
- `schedbench64-test`, plain and with `KERNEL64_FEATURES=x2apic`, under KVM: the loaded wake.
- `smp64-test` (2, 4 and 20 CPUs) and `protect64-test`, with `KERNEL64_FEATURES=x2apic`: wake-ups, TLB shootdowns and IPIs in x2APIC mode. The boot log must say `[apic] x2APIC mode: asked for`.
- Under TCG (`TAAJ_ACCEL=tcg`) with the feature: `[apic] xAPIC mode: apic=x2apic asked for, and this CPU has none`, and every test as before.
- The plain `boot64-test`, `smp64-test` and `aarch64-test`: unchanged (the xAPIC), with the new `[apic] xAPIC mode` line in the log.

---

## 694 · The idle states' counters, through ENERGY_INFO's longer reply (idle-stats-1: K157)

[The entry](journal/694-idle-stats-1.md)

If `top64-test` fails on the idle line, read what `energy` said. "this kernel does not count its idle states" means the kernel didn't see `IDLE_ASK`: look at `ipc::energy_info`'s first-word read. A list of states means a table was handed over, which can't happen yet without `system.power`. If `energy` failed altogether, check ENERGY_INFO's return value: it is now the word count, and `abi::decode` takes any non-negative count as success.

---

## 695 · Each CPU's speed chosen from its load (perf-loop-1, K157's P-states, step 2: the scheduler's half)

[The entry](journal/695-perf-loop-1.md)

Host tests in the day (boot tests run at night):
- `cargo test --lib` (kernel64, the host's triple): 371 passed, 8 of them new, in `perf::governor`:
  - `a_periodic_waker_never_holds_the_boost`: an INTERACTIVE thread woken every 10 ms for a second, 0.5 ms of work each time, under saver.
    - Only its first wake-up boosts, there are at most 3 writes, and at most 20 ms of the second is spent above the slowest speed.
    - A 50 ms period is inside the guard too, and each wake-up restarts it.
    - A key press after a quiet spell boosts; the same thread again at once does not; another thread is its own.
    - Two threads sharing a slot give a boost too many, never one too few.
  - `the_target_is_a_quarter_over_what_was_used_at_the_speed_it_ran`: idle, fully busy at the slowest (one step up), half busy, fully busy, 80 % and 81 % at turbo, an unknown current entry, and a share over 1024.
  - `the_limit_and_the_policies_bound_the_choice`: `_PPC`, a limit past the end, performance, saver's middle (two entries and one), no table, and each profile's policy.
  - `the_window_is_ten_to_a_hundred_milliseconds`, with `share`'s edges.
  - `one_change_per_window_and_only_when_it_changes`: the climb from 800 MHz to turbo, no write when nothing changed, and the rows per CPU.
  - `a_table_being_written_changes_nothing`: None leaves the window to the next look.
  - `the_boost_goes_to_the_fastest_allowed_for_one_window`: at once, to `_PPC`'s entry and not turbo, held for the window, then the rule; saver's boost goes to saver's fastest.
  - `a_new_table_starts_again_and_none_stops`: Notify 0x80's lower limit, a boost on a new table, and a table taken away (once).

  Track C's `perf::tests` (6) still pass.
- `cargo check --release` of the kernel, x86_64 and AArch64: clean.
- `cargo check --release --bin init` (user): clean.

**Boot tests for the night:**
- QEMU and KVM have no EIST (and under KVM, a hypervisor), so no table is taken and the governor does nothing past `due`. Every boot should be as before. Run `thermal64-test`, `smp64-test`, `schedbench64-test` and `audio64-test` (the interactive boost path, never taken without a table).
- `aarch64-test`, `aarch64-smp-test`: unchanged.
- The real test is a real Intel PC without HWP (K1). `energy` should show time at several speeds, with the speed climbing under `cprimes` and falling back when idle.

---

## 696 · sysinfo shows power (sysinfo-power: K246, K247 with K227)

[The entry](journal/696-sysinfo-power.md)

`sysinfo64-test` and `aarch64-sysinfo-test` now also look for the Power line.

---

## 697 · The night's batch 14, built (night-b14)

[The entry](journal/697-night-b14.md)

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors. One warning on x86-64, the expected `set_energy_saving`. The host tests: 573 pass. `abi`: 79 pass.
- **`user`:** checked for x86-64, AArch64 and RISC-V: no errors, no warnings.
- **`libc`:** checked for x86-64, AArch64 and RISC-V.
- **Host tests:** `devices` 66.
- **The rest:** `tools/lanes-check.py`, `tools/marker-check.py`, `tools/journal-check.py`. `ready-check --full` is not run here: the runner runs it before the batch's test64 (the coordinator's word).
- **The night's boot tests** (order.md): `schedbench64-test` (plain, and `KERNEL64_FEATURES=x2apic` under KVM), `smp64-test` (2, 4 and 20 CPUs), `smp4-repeat.sh IMAGE OUT 20`, `aarch64-test` (`smp4`, `smp8`, `smp20`), `trace64-test`, `ipcparts64-test`, `top64-test`, `sysinfo64-test`; the RISC-V and LoongArch boots (bug 1).

## Merged forward (2026-12-12)

`night-b2` was moved: its FP self-test fix (TheKernel 7a6f2cb), then `main` merged in, with batches 1 and 3 and the test disks' sizes worked out (TheKernel d239df3, TheTaaJ bb57b828). This batch was built on the old `night-b2`, so `night-b13`, already merged forward, was merged into it, in both repositories (a fast-forward push, nothing forced). It merged with no conflict.

---

## 698 · Every disk on an AHCI controller found, and each started on its own port (ahci-ports-1: K9's "more than one disk", step 1)

[The entry](journal/698-ahci-ports-1.md)

If a boot with a SATA disk fails after this branch, look at `[ahci] ... disk on port N`. If N moved, `start`'s choice changed: it must still be the first port that said it holds a disk, and the probing must run only when none said so. Rerun `cd ahci && cargo test`.

---

## 699 · The ahci driver serves every disk on its controller (ahci-ports-2: K9's "more than one disk", step 2)

[The entry](journal/699-ahci-ports-2.md)

If a machine with one SATA disk fails after this branch, check that init gave no extras: `startup_handle(5)` must be None. The path is then exactly the old one. With extras, the driver says `[ahci] N disks on the controller (ports [...]); M more channels from init`.

---

## 700 · init offers the installer's free names to a SATA system disk's controller (ahci-ports-3: K9's "more than one disk", step 3)

[The entry](journal/700-ahci-ports-3.md)

If `ahci64-test` fails on its old checks (disk check, the stall), the several-disk path is at fault: the doorbell, or a thread. Look for `[ahci] the disk on port N is no longer served`, and for a disk check that hangs about 1 s per command (a lost doorbell: only the one-second look then finds the completions). If only the new lines fail, look at init's offer line and ahci's ports line first.

---

## 701 · NVMe disks go to their idle power states by themselves (nvme-apst-1: K83's first device, APST)

[The entry](journal/701-nvme-apst-1.md)

If `nvme64-test` fails only on the APST line, look at the driver's log: if it shows a table or "refused" under QEMU, either QEMU started offering APSTA (a newer QEMU) or IDENTIFY's bytes 263/265 were read wrong. If the disk check fails right after the start, the SET FEATURES for APST was sent and the controller was left in a bad state: QEMU should answer "invalid field" to an unknown feature, so look at `enable_apst`'s APSTA check first.

---

## 702 · SATA links sleep when idle, as Linux's laptop default (ahci-alpm-1: K83's second device, ALPM)

[The entry](journal/702-ahci-alpm-1.md)

If `ahci64-test` fails only on the new LPM line, look at what the driver said instead. "neither HIPM nor DIPM" or "on" under QEMU would mean QEMU's CAP gained PSC/SSC (a newer QEMU), so the expected line must change. If disk checks fail after the start, look for a SET FEATURES (0xEF) refused or hung: under QEMU none should be sent, because the plan is off.

---

## 703 · Machine-keyed disk quirks: the machine's SMBIOS names reach the drivers, and Linux's remaining APST and LPM quirks (dmi-quirks-1: K83)

[The entry](journal/703-dmi-quirks-1.md)

If a real machine's quirk does not hold, run `sysinfo`: its board and machine lines are what the drivers compare, exactly. A firmware that pads with spaces is handled. One that writes a different case is not, as in Linux.

---

## 704 · AHCI: NCQ's error log - only the failed command fails, the others are sent again (ahci-ncq-log-1: K9)

[The entry](journal/704-ahci-ncq-log-1.md)

The log is read only on a disk's own refusal of a queued command. QEMU never produces one, so the host tests are the only check until real hardware does. A disk that names a wrong tag can never make the driver send a command it did not have in flight, or fail one that had finished.

---

## 705 · AHCI: 4Kn disks - sectors of 4096 bytes behind the block protocol's 512 (ahci-4kn-1: K9)

[The entry](journal/705-ahci-4kn-1.md)

A 4Kn disk on QEMU's AHCI cannot be made. When one is at hand, check its startup line (`4096-byte sectors`, 7 deep) and that an MBR written at sector 0 (one 512-byte sector: a read-back-and-write) leaves the rest of the disk's first sector as it was.

---

## 706 · Track C's 4Kn AHCI with Track E's TRIM and IOMMU (ahci-4kn-iommu)

[The entry](journal/706-ahci-4kn-iommu.md)

The night's tests, after this branch is merged in `ahci-4kn-1`'s place (`devices.md` line 29):

- `ahci64-test`, `discard64-test` (AHCI's TRIM, the image read back).
- `iommu64-test`: `[block] clients' memory mapped for the device through the IOMMU (K80): no copies` on the AHCI disk.
- `nvme64-test`: APST's lines, and the discard line.

QEMU gives no 4Kn SATA disk, so the 4Kn paths are host-tested only. On a 512-byte disk, every transfer takes `begin_at` when the IOMMU is in use, as before.

---

## 707 · A queued begin_at resent at the client's memory, host-tested (ahci-4kn-iommu-resend)

[The entry](journal/707-ahci-4kn-iommu-resend.md)

- `cargo test` in `ahci/`. The test needs the sim's `hold_queued`, `fail_next` and NCQ log (`ncq_error`).
- If the test fails on the resent PRD list, `queue(n)` rebuilt a command from the slot's buffer. A client's data would then be lost, or the slot's stale bytes written to the disk.

---

## 708 · The night's batch 15, built (night-b15)

[The entry](journal/708-night-b15.md)

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors. The one warning is x86-64's `threads::set_energy_saving` never being used, which sched.md expects. Host tests: 573 pass; `abi`: 79 pass.
- **`user` and `libc`:** `user` checked for x86-64, AArch64 and RISC-V; `libc` for x86-64, AArch64 and RISC-V. No errors, no warnings.
- **Host tests:** `ahci` 51, `nvme` 34, `devices` 68. The three and four test-only warnings in `ahci` and `nvme` are the ones devices.md lists.
- **The rest:** `make idl-check`, `tools/lanes-check.py`, `tools/marker-check.py` and `tools/journal-check.py` pass. `ready-check --full` is not run here, because the runner runs it.
- **The night's boot tests** (order.md): `ahci64-test` (a disk per port, the installer's names, link power), `nvme64-test` (APST, and the N60z quirk), `suspend64-test`, `sysinfo64-test`.

## Merged forward (2026-12-12)

`night-b2` was moved: its FP self-test fix (TheKernel 7a6f2cb), then `main` merged in, with batches 1 and 3 and the test disks' sizes worked out (TheKernel d239df3, TheTaaJ bb57b828). This batch was built on the old `night-b2`, so `night-b14`, already merged forward, was merged into it, in both repositories (a fast-forward push, nothing forced). TheKernel's `ahci-test.sh` conflicted: this batch's q35 line had "32768 sectors (16 MiB)" written in, where `main` works the size out; its `$SECTORS` and `$MIB` are used. The second disk is the test's own, 48 MiB, made by it, so its numbers stay.

---

## 709 · PCI interrupt routing from `_PRT`, step 1: worked out by power, applied by the kernel (K14)

[The entry](journal/709-k14-prt-1.md)

Copied from this entry's "How I checked it" and "Boot tests: for the night" above, so that `docs/testing-notes.md` has it. The user's rule for the day (2026-12-04): develop only, tests at night - no boot of this branch has run yet.

Host tests and builds, done:

- `cd aml && cargo test`: 16 passed (3 new). `cd kernel/abi && cargo test --lib`: 63 passed (1 new).
- `make iso64` (the PC's kernel, power, everything) and `make kernel-aarch64`: built, no warnings.
- `make idl-check`: passed.

For the night, on this branch as pushed:

1. `make boot64-test` and `make thermal64-test` (Track C's power service at boot). Wanted: power's new line, `[power] ACPI: \_SB_.PCI0 (bus 0) routes 128 PCI pins to GSIs 16-23 (_PRT)`, and nothing else changed.
2. `make aarch64-test`: no change wanted (the `virt` board's power service is PSCI's).

No boot can use the route yet: that is step 2.

---

## 710 · PCI interrupt routing from `_PRT`, step 2: init asks power, tells the kernel (K14)

[The entry](journal/710-k14-prt-2.md)

Copied from this entry's "How I checked it" and "Boot tests: for the night" above, so that `docs/testing-notes.md` has it. The user's rule for the day (2026-12-04): develop only, tests at night - no boot of this branch has run yet.

Host tests and builds, done:

- `make user64` and `make user-aarch64`: built, no warnings.
- `make kernel64-test`: every crate it reached passed (aml's 16, abi's 63, the kernel's 344, ...), then it stopped at `fileserver`'s tests: `missing field 'wakeups' in initializer of 'abi::ProcessEntry'` (`fileserver/src/proc.rs:262`). Not this branch's: TheKernel's power-2 (b88e152) added the field, and `ec-1`'s superproject, which this is on, has not updated that test yet. Told to the coordinator.

For the night, on this branch as pushed:

1. `make boot64-test`, `make ahci64-test`, `make usb64-test`, `make nvme64-test`: no `[init] ... has no MSI` line wanted, and nothing else changed.
2. The e1000 tests (`e1000-64-82540em-test`, `-82574l-test`, `-ip-test`, `-tcp-test`): if QEMU's 82540EM has no MSI, the card's driver now starts after power, with `[init] card: 00:0N.0 has no MSI: INTA# arrives at GSI 1N`, then the kernel's `[pci] ...: pin INTA# wired to GSI 1N (level, active low)` when e1000 asks for WIRED, and the card working on that line. Watch that `net` copes with its card's driver starting a second or two later.
3. `make power64-test`, and a press while a route is owed (on an e1000 machine, if QEMU's 82540EM has no MSI): it must switch off as before.
4. `make ahci64-test` with two disks (the installer's other disk held, if its controller had no MSI - QEMU's ICH9 has MSI, so no change wanted).

---

## 711 · Wired pins behind PCI bridges, and the disk drivers on their pins (k14-prt-3, K14)

[The entry](journal/711-k14-prt-3.md)

- `make prt64-test` (needs OVMF and clang). Its log is `build/prt64.log` (`.clean`, `.out`).
- Look for:
  - `[init] card: XX:01.0 has no MSI: INTA# arrives at GSI N, through 1 bridge as INTB# of 00:08`;
  - the same for the disk's driver at XX:02.0, as INTC#;
  - `[e1000] ...: ..., its pin, wired`.
- **If the init lines name no bridge,** the kernel's `PIN_AT_ROOT` found none above the bus. Check `bridge_above`: the bridge's secondary bus (config 0x19).
- **If they say "power did not say in time",** power's `_PRT` has no entry for the root slot and pin: the swizzle reached the wrong slot.

---

## 712 · A modern virtio disk on its pin, through its ISR structure (blk-pin-1, K14)

[The entry](journal/712-blk-pin-1.md)

- `make prt64-test` boots twice. The second boot's log is `build/prt64.log.modern` (`.clean`, `.out`).
- Look for:
  - `[init] disk...: XX:03.0 has no MSI: INTA# arrives at GSI N, through 1 bridge as INTD# of 00:08`;
  - `[blk] virtio disk at XX:03.0, the modern interface: ..., its pin's interrupts (wired)`.
- **If blk says `not on its pin: <why>`,** the capability's ISR is outside what was mapped. The reason names which check failed.
- **If the boot hangs at the disk's first read with no such line,** the pin is not being let down. Check that `interrupt_seen` reads the ISR, and that the line's GSI is the one init was told.

---

## 713 · The virtio GPU ready for its pin, and the ISR's "not ours" (gpu-pin-1, K14)

[The entry](journal/713-gpu-pin-1.md)

- `make screen64-test`: the GPU boot (`build/screen64.log.gpu`) should say `[gpu] virtio GPU at ...: a 800x600 screen, MSI-X interrupts`, as before.
- If it says `not on its pin`, the device came up without MSI-X. Look at QEMU's `virtio-gpu-pci` options.

---

## 714 · The GPU's pin routed after it starts (gpu-pin-2, K14)

[The entry](journal/714-gpu-pin-2.md)

- `make prt64-test`. The second boot's log is `build/prt64.log.modern`.
- Look for, in order:
  - `[gpu] virtio GPU at XX:04.0: ..., polled`;
  - `[init] gpu: XX:04.0 has no MSI: INTA# arrives at GSI N, through 1 bridge as INTA# of 00:08`;
  - `[gpu] on its pin now`;
  - `[gpu] a flush on its pin shown`;
  - `[shell] ran "echo pin"`.
- **If init's line is missing,** check that the GPU started before power and that `wired_only_pin` saw no MSI or MSI-X.
- **If the driver says "not routed within 60 s",** power answered late or not at all: look for init's `has no MSI, and ...` line.
- **If it is on its pin but no flush is shown,** the ISR is not being read down. Check `take_pin` and the read in `command`.

---

## 715 · Device op numbers made unique: ROUTE 10, PIN_AT_ROOT 11 (devices-ops-renumber)

[The entry](journal/715-devices-ops-renumber.md)

- No boot changes. `prt64-test` and `power64-test` must pass as before: they reach the ops only through their names.
- If a K14 boot says `the kernel refused ...'s route: InvalidArgument`, the kernel and `user` were built from different `abi` versions. Rebuild both.

---

## 716 · power's route answers read before its kinds (k14-route-first, K14)

[The entry](journal/716-k14-route-first.md)

- `prt64-test` must pass as before: its routes are GSIs 16 to 23.
- If a held driver on real hardware is started "without INTx#" at the 10 s deadline while power did answer, check `routes.owed()` and the message's length.

---

## 717 · power's Route made 12 (k14-power-route-12, K14)

[The entry](journal/717-k14-power-route-12.md)

- `prt64-test` must route as before.
- If init's routes are never answered after the merge, power was built with an old `abi`: the question's first byte must be 12.

---

## 718 · usb-pin-1: the xHCI on its pin when it has no MSI (K14)

[The entry](journal/718-usb-pin-1.md)

- `make prt64-test` (OVMF and clang). Its log is `build/prt64.log`.
- Look for:
  - `[init] usb: 01:03.0 has no MSI: INTA# arrives at GSI N, through 1 bridge as INTD# of 00:08`;
  - `[usb] xHCI 1.0 controller at 01:03.0: ..., its pin's interrupts (wired)`;
  - `[usbhid] port 1: keys from 0627:0001`.
- **If usb says `polled`,** `WIRED` was refused: look for `[init] usb ... started without INTA#`.
- **If the keyboard never comes but usb took its pin,** the line is stuck. Look at `interrupt_seen` first.
- `usb64-test` (MSI-X under QEMU) should not change.

---

## 719 · The network cards' rings on MSI-X vectors of their own (k79-nic-msix-1)

[The entry](journal/719-k79-nic-msix-1.md)

- **route64-test's log** now has, on x86_64:
  - `[nic] virtio network card at ...: ..., MSI-X interrupts, receive on entry 0 and transmit on entry 1 (each entry's line on CPU (entry, round the CPUs))`;
  - `[e1000] Intel 82574L at ...: ..., MSI-X interrupts`, then `[e1000] MSI-X: receive on entry 0, transmit on entry 1, the link and the rest on entry 2, ...`;
  - the kernel's `[pci] 00:0X.0: MSI-X entry 1, a line of its own, message to 0xfee01000` (one per card) and `... entry 2 ... 0xfee02000`.
- **"the card refused a second MSI-X entry"** in any log means that card fell back to one entry. It still works, but the check fails for it.
- **A test with fewer than 3 CPUs** places entries round the CPUs there are: with 2, entry 2 goes to `0xfee00000`.

---

## 720 · The modern virtio network card on its pin (nic-pin-1, K14 step 7)

[The entry](journal/720-nic-pin-1.md)

- `prt64-test`'s second boot must show `[nic] virtio network card at ..:05.0, the modern interface: ..., its pin's interrupts (wired)` and `[net] this machine is ...`.
- `[nic] not on its pin: ... - polled` names why the ISR couldn't be read; the card then works polled.
- If DHCP fails while nic says it is on its pin, look for a pin that stays up, in the kernel's line statistics. That would mean the ISR read did not happen.

---

## 721 · The night's batch 16, built (night-b16)

[The entry](journal/721-night-b16.md)

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors. The one x86-64 warning is `set_energy_saving`, which sched.md expects. Host tests: 575 pass; `abi`: 80.
- **`user` and `libc`:** `user` checked for x86-64, AArch64 and RISC-V; `libc` for x86-64, AArch64 and RISC-V. No errors and no warnings.
- **Host tests:**

  | Crate | Tests |
  |---|---|
  | `aml` | 16 (`_PRT`'s routing) |
  | `devices` | 71 |
  | `e1000` | 20 |
  | `usb` | 111 |
  | `virtio` | 35 |
  | `protocols` | 44 |

- **The rest:** `make idl-check`, `tools/lanes-check.py`, `tools/marker-check.py` and `tools/journal-check.py`.
- **The night's boot tests** (order.md):
  - `prt64-test`: both boots, with the nic on its pin;
  - `thermal64-test`, `power64-test`, `route64-test`;
  - `intremap64-test` together with `prt64-test`;
  - `usb64-test`, `screen64-test`;
  - the RISC-V and LoongArch boots (bug 1).

## Merged forward (2026-12-12)

`night-b2` was moved: its FP self-test fix (TheKernel 7a6f2cb), then `main` merged in, with batches 1 and 3 and the test disks' sizes worked out (TheKernel d239df3, TheTaaJ bb57b828). This batch was built on the old `night-b2`, so `night-b15`, already merged forward, was merged into it, in both repositories (a fast-forward push, nothing forced). It merged with no conflict.

---

## 722 · Volume and mute; FLAC files played (sound-2: K237, K238's first part)

[The entry](journal/722-sound-2.md)

`audio64-test` now also plays a FLAC file (flac/testdata/tone24.flac) and checks it in the recording, and plays the WAV file at `volume 70` (0.49 of the first peak, within 5 points) and muted (no tone, its bytes still sent). The driver's byte counts are `88200 52920 44096 529200 88200 52920 44096 44096`. `mixed-tones.py` checks the longest tone, not the last. `make host-test` runs the `flac` crate's tests; `tools/fuzz.sh` has a `flac` target. To remake the FLAC test files: `python3 tools/flac-fixtures.py flac/testdata` (needs libsndfile with FLAC).

---

## 723 · Less delay for sound: the card's interrupt paces it (sound-3: K239)

[The entry](journal/723-sound-3.md)

`audio64-test` now also checks the delay: the driver says at each drain `ahead of the card A to B ms, C on average; lead L ms, U underrun(s)`; every one of its eight must be said, none may average past 100 ms (the old lead), and at least one must average 30 ms or less. Under KVM here every one is 17 ms with no underrun. Under TCG, on a loaded machine, the lead may grow (10 ms per underrun, a short gap each): the test allows that, and says the averages.

---

## 724 · A USB speaker: isochronous transfers, and its class driver feeding the audio service (usb-iso-1: K240)

[The entry](journal/724-usb-iso-1.md)

`usbaudio64-test` (new, in test64 after audio64-test): one machine, about a minute. It needs QEMU's `usb-audio` device and its `wav` audiodev (both in Ubuntu's `qemu-system-x86`). A failure names what was missing; the recording is `build/usbaudio64.log.wav` and its tones `build/usbaudio64.log.tones`. Under TCG a loaded host may show underruns (the lead then grows, as on the HD Audio card); the test fails only past 100 ms ahead on average, a refused batch, or a tone missing.

---

## 725 · The mixer at 48 kHz, a windowed-sinc resampler, 24-bit and multichannel sound, and the codec quirk table (sound-4: K242, K241)

[The entry](journal/725-sound-4.md)

`audio64-test` and `usbaudio64-test` now expect the 48 kHz byte counts. A failure in "the driver played N bytes" with numbers near 44.1 kHz's (88200, 52920, 44096) means an old `mixer` in the image. The frequency-response test is the resampler's check; it takes about 2 s in a debug build (`cargo test` in `hda/`), 0.2 s in release.

---

## 726 · WAV files of every common encoding: 8-bit, float, A-law and mu-law (sound-5: K48's rest)

[The entry](journal/726-sound-5.md)

`audio64-test` now plays ten sounds. A failure listing eight byte counts ("... 47996 47996") means the image's `play` refused the mu-law and float files: look for `play: tone-mu.wav: ...` in the log. "only PCM of 16, 24 or 32 bits" there means an old `play`. A failure in the tones with only six found means the same. `wav`'s host tests take well under a second.

---

## 727 · Dither when the mixer cuts 24 bits to 16 (sound-6)

[The entry](journal/727-sound-6.md)

If `audio64-test` fails only on a tone's peak, by a step or two, that is the dither, and the check's margin is too tight. With 8192-step tones it should never happen. `dither_keeps_a_sound_under_one_step_and_adds_no_tone` measures with floats on the host, in about 0.1 s.

---

## 728 · Recording at 24 bits (sound-7)

[The entry](journal/728-sound-7.md)

If `audio64-test` fails at "record did not fall back to 16 bits on a 16-bit card", look for `record: the sound card cannot play that rate or that many channels`. That means the driver refused the 16-bit retry too, or an old `record` that does not know BITS printed its usage. The second `[audio] recording:` line (`22050 Hz, 1 channel(s), 16-bit`) shows the retry reached the driver.

---

## 729 · The WAV reader fuzzed (sound-8)

[The entry](journal/729-sound-8.md)

`tools/fuzz.sh run 60 wav` should end `crashes 0`. A failed check is a crash too, with its input in `build/fuzz/crashes/wav/`:
- "a longer prefix changed the format": `wav::header` read past a chunk it had not all been given;
- "converted to the wrong length": a new encoding whose `sent_bits` and `convert` disagree.

---

## 730 · Sound through virtio-snd: AArch64's voice (vsound-1)

[The entry](journal/730-vsound-1.md)

- `make aarch64-sound-test` writes these logs:
  - `build/aarch64/sound.log`: `[vsound] virtio sound: 2 stream(s), 0 jack(s) (0 plugged in); out: stream 0, 16 and 32-bit` (QEMU's defaults), `[vsound] playing: ...`, `beep: 440 Hz for 500 ms, played`, and `[vsound] played N bytes (N ms), 0 underrun(s), 0 message(s) from the device dropped`;
  - `build/aarch64/sound.log.wav`: QEMU's recording; play it on the host to hear the two tones;
  - `build/aarch64/sound.log.tones`: what `wav-tones.py` found.
- If it fails with "vsound did not find the device's output stream", look for `[vsound] the device would not start: ...` in the log. "the legacy interface" there means `force-legacy=false` was lost from the QEMU line.
- By hand: `make run-aarch64 RUN_A64="-global virtio-mmio.force-legacy=false -audiodev pa,id=snd0 -device virtio-sound-device,audiodev=snd0"` (PulseAudio, which WSLg has), then `beep` or `say Hello`.

---

## 731 · virtio queues: what the device gives back, checked (virtio-used-1)

[The entry](journal/731-virtio-used-1.md)

Two new log lines, both seen only with a device that lies: `[<driver>] the device gave back on its <queue> queue what it was not given ... (said once)`, and `[<driver>] the device broke its <queue> queue ...: ending, to be started afresh` (exit code 9, then init's restart). A normal boot shows neither; if a night log has one, the device or the hypervisor lied.

---

## 732 · vsound acts on what its queues found (vsound-2)

[The entry](journal/732-vsound-2.md)

- The two lines from virtio-used-1, now from vsound too. A normal boot shows neither.

---

## 733 · usb-iso-1's numbers made unique: ISO 17, SPEAKER 9 (usb-numbers-1)

[The entry](journal/733-usb-numbers-1.md)

- `usbaudio64-test` must pass as before.
- A USB speaker named as a serial adapter in `usb`'s log means a mixed build: rebuild `usb` and `usbaudio` together.

---

## 734 · Ctrl+Alt+SysRq: the kernel's state on the serial line (debug-1: K222; K224 asked of TheJat-WSL)

[The entry](journal/734-debug-1.md)

`sysrq64-test`: 4 CPUs, Ctrl+Alt+SysRq on the PS/2 keyboard; every CPU must answer the dump's NMI and be reported, the threads listed (`kbd`'s running, the shell's, the idle threads), and the system must go on (`== end ==` after it). Under KVM and TCG alike: the NMI does not depend on timing, only the wait for the answers (about 50 million spins) does.

---

## 735 · The watchdog: a hung kernel found, recorded and reset (watchdog-1: K223, K222's rest)

[The entry](journal/735-watchdog-1.md)

`make hang64-test` (new, in `test64` after `crash64-test`): builds the `fault-hang` kernel, boots it on q35 with two CPUs (`-global ICH9-LPC.noreboot=off -action reboot=reset`), and checks: the TCO armed; CPU 1 hung; `*** KERNEL HUNG` once; the record saying where CPU 1 was (`hang_here`) and CPU 0; the reset left to the hardware (the kernel did not reset it); the second boot finding the record and going on; `log -s crash` showing the hang and the hung CPU's place. About 30 s of boots.

`make sysrq64-test` now boots three machines at once: the PS/2 keyboard (as before), a USB keyboard on qemu-xhci (`[usbhid] ... asked of usb`, one dump, `usb` listed as running, the system going on), and - where QEMU has AArch64 - `virt` with a virtio keyboard (`[hid] Ctrl+Alt+SysRq`, one dump for 2 CPUs).

Every boot on q35 now has the TCO armed: a kernel that stops (a panic, a hang) there is reset 24 s later - with `-no-reboot`, QEMU quits.

---

## 736 · watchdog-1's USB message made unique: DUMP 18 (usb-numbers-2)

[The entry](journal/736-usb-numbers-2.md)

- `sysrq64-test` (its USB keyboard half) must pass as before.

---

## 737 · Intel's I219, step 1: which one, the ME's semaphore, the NVM read only (i219-1: K5)

[The entry](journal/737-i219-1.md)

New log lines, only on a machine with an I219 (QEMU has none, so no test looks for them):
- `[i219] Intel <model> (<family>) at bb:dd.f: address ..., PHY 0x..., link up|down, rings of 32 and 16, MSI interrupts|polled`;
- the refusals, each naming its rule: `[i219] Intel <model> at bb:dd.f: <why> - not driven`;
- Linux's warnings, in Linux's words.

The e1000 boots' lines don't change.

---

## 738 · Realtek RTL8111/8168: the crate (rtl8168-1: K6) - step 1 of 2

[The entry](journal/738-rtl8168-1.md)

When a PC with an RTL8111/8168 is at hand, the driver's start-up line names its XID. Refused revisions say why.

---

## 739 · A packet for an outside security review (security-1: K250, MaK-WSL's part)

[The entry](journal/739-security-1.md)

No code: nothing to boot. `python3 tools/ready-check.py` for the journal's form.

---

## 740 · The installer: not built, and why

[The entry](journal/740-devices-install.md)

Nothing to test: nothing was built here. The installer that came later has `make install64-test`.

---

## 741 · AArch64's message interrupts spread over the CPUs (k79-a64-spread-1)

[The entry](journal/741-k79-a64-spread-1.md)

- Every AArch64 log has a line for each message interrupt a driver takes: `[irq] message interrupt 80 (v2m), entry 0: raised on CPU 0`.
- `aarch64-pci-test`'s NVMe log (`build/aarch64/pci.log.nvme`) shows entries 0 to 3 on CPUs 0 to 3.
- A line raised on CPU 0 for an entry above 0 means that CPU wasn't started (or wasn't taking interrupts) when the driver asked.

---

## 742 · The ITS's LPIs spread over the CPUs (k79-a64-its-1, K79-its)

[The entry](journal/742-k79-a64-its-1.md)

- On a GICv3 (`aarch64-its-test`, `build/aarch64/pci-its.log.nvme`, or as the Makefile names it), each MSI-X entry's line says `[irq] message interrupt 8192 (ITS), entry 0: raised on CPU 0`, then 8193 on CPU 1, and so on.
- `[irq] ITS: CPU n takes no LPIs (why)` means that CPU's redistributor or collection couldn't be set up. Its devices' messages still work, on the boot CPU.
- `[irq] ITS: CPU 16 and those after it have no collection ...`, once, on a machine of more than 16 CPUs: their MSI-X entries' messages go to the boot CPU. That is expected, not a fault. Raise `its::COLLECTIONS` (at most 32) if it matters.
- `[irq] ITS: events not moved: (why)` means the ITS refused a MOVI or SYNC when a CPU left or came back.

---

## 743 · AArch64's log by the PL011's transmit interrupt (k22-a64-tx-1, K22)

[The entry](journal/743-k22-a64-tx-1.md)

- In an AArch64 boot log, `[serial] the port's interrupt 33 is the kernel's: its transmit half writes programs' output (K22)` means the line was taken. After it, `[selftest] serial: N bytes by M transmit interrupts in T ticks; A lost ones asked again`.
- **If AArch64 typing stops responding:** check that IMSC's receive bits come back on. Every wait on the serial driver's line goes through `controller.rearm` → `pl011::receive_interrupt(true)`.
- **If output stalls:** the tick's `ask_again` toggles the transmit half when the queue is empty and no interrupt came; the "lost ones asked again" count shows it.
- To see whether this change is the cause: the polled path is untouched, so a kernel built without the `take_console_line` call behaves as before.

---

## 744 · Drivers killed at random points, and two at once (k82-kill-2, K82)

[The entry](journal/744-k82-kill-2.md)

- `kill64-test` prints set d's crash point and seed first. If a disk fails only in set d, run it again with that seed: `KILL_SEED=S make kill64-test`.
- **If a disk fails with "did not die mid-write 4 times"** and set d's N is near 24, killcheck wrote fewer than N times in that set. Lower the range (`RANDOM_N` in kill-test.sh), don't raise the count.
- **The "both" PC's log** is `build/kill64.log.both` (`.clean`, `.got1`, `.got2`, `.curl1`, `.curl2`, `.dump`). Its result line is `both: blk killed mid-write and nic mid-send in the same run, both restarted; ...`.

---

## 745 · A race hunt over the kill points (k82-hunt-1, K82)

[The entry](journal/745-k82-hunt-1.md)

- To run: `tools/kill-hunt.sh 20` (20 seeds), or `SEEDS="1234 999" tools/kill-hunt.sh` to repeat two. Results are in `~/scratch-taaj/kill-hunt/summary.txt`.
- A failing seed's logs are in `seed-S/`. `KILL_SEED=S make kill64-test` repeats it as one ordinary run.
- **"not run - the test lock was not free within an hour"** means something else held `/tmp/taaj-test64.lock` the whole hour, a night test say. The hunt stops there and runs no round without the lock.

---

## 746 · The night's batch 17, built (night-b17)

[The entry](journal/746-night-b17.md)

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors. The one x86-64 warning is `set_energy_saving`. Host tests: 586 pass; `abi`: 80.
- **`user` and `libc`:** `user` was checked for x86-64, AArch64 and RISC-V, and `libc` for x86-64 and AArch64. No errors and no warnings.
- **Host tests:**

  | Crate | Tests |
  |---|---|
  | `usb` | 121 |
  | `devices` | 71 |
  | `e1000` | 38 |
  | `rtl8168` | 9 |
  | `hda` | 37 |
  | `wav` | 8 |
  | `flac` | 7 |
  | `virtio` | 40 |
  | `protocols` | 44 |
  | `aml` | 16 |

- **The rest:** `make idl` (no change), `make idl-check`, `tools/lanes-check.py` and `tools/marker-check.py`.
- **The night's boot tests** (order.md):
  - `audio64-test`, `usbaudio64-test`, `aarch64-sound-test`;
  - `sysrq64-test`, `hang64-test`, `crash64-test`;
  - `aarch64-pci-test`, `aarch64-its-test`;
  - `kill64-test`, and the serial-heavy AArch64 boots (`aarch64-test`, `-edit-`, `-keys-`, `-log-`, `-menu-`, `-stall-`, `-trace-`, `-uefi-test`);
  - the RISC-V and LoongArch boots (bugs 1, 4 and 6).

## Merged forward (2026-12-12)

`night-b2` was moved: its FP self-test fix (TheKernel 7a6f2cb), then `main` merged in, with batches 1 and 3 and the test disks' sizes worked out (TheKernel d239df3, TheTaaJ bb57b828). This batch was built on the old `night-b2`, so `night-b16`, already merged forward, was merged into it, in both repositories (a fast-forward push, nothing forced). It merged with no conflict.

---

## 747 · CPUs taken offline and back while running (sched-24, K256's third part)

[The entry](journal/747-sched-24.md)

Host, in the day:
- `cargo test --lib` (kernel64), the six new `sched::tests`:
  - `an_offline_cpu_runs_nothing_and_its_threads_run_elsewhere`: eight threads on four CPUs, CPU 2 offline: its queue moved, it was asked, it ran nothing in 20 rounds, all eight ran on the others; back, it ran again;
  - `offline_is_refused_for_cpu_0_a_pinned_thread_and_twice`: CPU 0, no such CPU, pinned (and nothing changed), widened then allowed, twice, the last CPU of a thread's two refused, `bring_online` of CPU 0 and twice;
  - `a_thread_kept_to_offline_cpus_only_is_kept_runnable`: an affinity set, and a thread made, naming only an offline CPU;
  - `a_thread_woken_after_its_cpu_left_is_queued_elsewhere`: not into the offline CPU's queue, no poke to it;
  - `a_cpu_going_offline_between_choice_and_push_gets_nothing`: the race hook `chosen`;
  - `offline_and_back_while_threads_are_made_ready_on_every_cpu`: four real threads choosing, blocking and waking while CPUs 1-3 go offline and back 300 times; no thread lost, consistent. Passed 200 times in a row; the `sched::` suite 50 times.
- `make kernel64-test`: passed, 1579 tests (the kernel library 343). The six offline tests again 100 times on the final code: all passed.
- `cargo build --release` (x86-64) and `cargo check --target aarch64-unknown-none`: no warnings. Clippy: nothing new on the lines changed.

**Boot tests for the night:**
- `smp64-test` and every x86-64 boot with several CPUs (`check-boot.sh`): `[selftest] CPU n taken offline and back (K256)`.
- `aarch64-test`'s boots with 2 and 4 CPUs, and `aarch64-its-test` (GICv3): the same line. The interrupts' moves are Track C's lines, `[irq] ...` (look for none saying a line was lost).
- Under KVM and TCG (`TAAJ_ACCEL=tcg`): the 50 ticks offline and the 200-tick wait to come back are by the tick, not by speed.

---

## 748 · An offline CPU switched off by the firmware, and started again (sched-25, K256's rest on AArch64)

[The entry](journal/748-sched-25.md)

Host, in the day:
- `cargo test --lib` (kernel64):
  - `psci::tests::answers_of_cpu_off_affinity_info_and_on_again`;
  - `hotplug::tests::a_cpu_goes_off_and_comes_back_one_step_at_a_time`;
  - `hotplug::tests::a_refusal_leaves_it_idling_and_answering`;
  - `hotplug::tests::a_shootdown_waits_for_no_cpu_that_is_off`;
  - `sched-24`'s six offline tests, again.
- `make kernel64-test`: passed, 1583 tests (the kernel library 347).
- `cargo build --release` (x86-64) and `cargo check --target aarch64-unknown-none`: no warnings. Clippy on both: nothing new on the lines changed; the two in `tlb.rs` were there before.

**Boot tests for the night:**
- `aarch64-test` (2 and 4 CPUs, GICv2) and `aarch64-its-test` (GICv3 and the ITS):
  - `[selftest] CPU n taken offline and back (K256): switched off by the firmware (PSCI CPU_OFF) and started again`;
  - `[smp] CPU n awake again (K256)`;
  - and no `[irq] ITS: CPU n takes no LPIs` after it.
- `smp64-test` and every x86-64 boot with several CPUs: `... (K256): idling offline (not switched off here)`.
- Under KVM and TCG on x86. AArch64 is always emulated here.

---

## 749 · CPUs offline and back for programs: CPU_STATE (90) behind the power right, and `cpus` (sched-26, K256)

[The entry](journal/749-sched-26.md)

Host, in the day:
- `cargo test --lib` (kernel64):
  - `hotplug::tests::a_programs_request_is_checked_before_anything_is_tried`;
  - `cap::tests::the_power_right_is_not_in_all_and_no_copy_adds_it`;
  - and `sched-24`'s and `sched-25`'s tests again.
- `make kernel64-test`: passed, 1585 tests (the kernel library 349). Both kernels build with no warnings. Clippy (kernel, both CPUs; `cpus`): nothing new on the lines changed.
- `cpus` built for x86-64 and AArch64.
- The trial merge with `origin/idle-states-1`'s kernel: clean, and it checks for both CPUs.

**Boot tests for the night** (to type at the shell of any boot with several CPUs, e.g. `boot64-test`'s, or by hand):
- `cpus`: `N CPUs, N online` and a line per CPU.
- `cpus off 1`: the power-right refusal above, and nothing changed (`cpus` again: all online).
- `cpus off 0`, `cpus on 1`, `cpus off 99`: the same refusal (the right is checked first). These refusals reach the checks behind it only from a program with `system.power`, which is the power service after `idle-states-1`.
- The test disks: `cpus` is a new file on them; `tools/disk-room.sh` will say if any is short of room.

---

## 750 · Shared libraries and prepared images: the design, and imaged's protocol (shlib-1, K216, J90)

[The entry](journal/750-shlib-1.md)

shlib-1 changes no program, so there is nothing to boot.
- `make idl-check`: every protocol is what idl/ says, no released layout changed under its version, and the C headers compile. Passed on 2026-12-10.
- `tools/lanes-check.py`: passed.

**Boot tests: none.** The protocol is first spoken in `imaged-1`, whose tests are `imaged64-test` and `aarch64-imaged-test`.

---

## 751 · Inside a program's start: libc's and init's steps timed (spawn-2, K212 step 2's first part)

[The entry](journal/751-spawn-2.md)

- On TheTaaJ, from `sh`: `export TAAJ_SPAWN_TIMES=1`, then any command - a `spawn times: ...` line on stderr per start, and `[init] spawn times: ...` in the log. Without the variable, nothing.
- `make boot64-test` passes with this branch: every start there runs without the variable.

---

## 752 · libc asks imaged for programs linked against shared libraries (spawn-3, K216's first code)

[The entry](journal/752-spawn-3.md)

Copied from this entry's "How it was checked" above, so that `docs/testing-notes.md` has it:

Under the lock, on this branch:
- `make libc-test` passed, with `imaged-test`'s 5 tests;
- `make tcc64-test` passed;
- `make libmake64-test` passed;
- `make boot64-test` passed, both before and after init's line was moved. Its two "panicked at serve.rs:784" lines are K148's file-service crash test, as expected.

The byte-for-byte comparison is in J90's table above: every C program built with this branch's changes stashed, then again with them, compared with `cmp`.

---

## 753 · The first imaged: "not dynamic" answered, a trivial image prepared and started, the rest refused with a reason (imaged-1, K216)

[The entry](journal/753-imaged-1.md)

- `make imaged64-test` and `make aarch64-imaged-test`: "imaged64-test passed", "aarch64-imaged-test passed".
- The log has, after `== asked ==`:
  - `imagedask: chello: not dynamic`;
  - `imagedask: chello-interp: an image of N bytes, sealed`;
  - `imagedask: chello-pie: refused: a position-independent program ...`.
- After `== spawned ==`:
  - `[imaged] prepared /chello-interp`, then "Hello from C" and `interp 0`;
  - `posix_spawn: imaged refused /chello-pie: ...`, then `pie 126`.

---

## 754 · Linking ahead of time: imaged links a program with its libraries from /system/lib into one static image; every program says its float ABI, and imaged refuses the other kind (shlib-2, K216 with hardfloat-1)

[The entry](journal/754-shlib-2.md)

- `make libc-test`: imaged-test 7 passed, imaged-plan-test 12 passed.
- `readelf -n build/c/chello`: a note from "TheTaaJ" of 4 bytes, 0 on soft-float targets, 1 on hard-float ones.
- `make imaged64-test`: "imaged64-test passed". After `== spawned ==` the log has:
  - `[imaged] linked /dynhello with libdyn.so ahead of time: N bytes, M relocations for the kernel, in T us`;
  - `dynhello: 42 from libdyn.so`, `dyn 0`;
  - `posix_spawn: imaged refused /dynmissing: its library libmissing.so is not in /system/lib`.
  
  - `[imaged] linked /dchello with libc.so ahead of time: ..., kept`, and `dchello 0`.
  
  After `== dclib ==` it has clib's own summary line.
  
  The `imaged-test:` lines at the end are libc's spawn times and imaged's `/dchello from its kept image` lines: the journal's numbers for TheTaaJ.

---

## 755 · Every file in /system says its signed SHA-256 (pkgfs-hash, K216 with J99)

[The entry](journal/755-pkgfs-hash.md)

- `cd fileserver && cargo test --release`: 87 passed. Among them `every_file_says_its_signed_hash`:
  - a file's attribute is its hash;
  - a directory, a link and a missing name have none;
  - setting one is refused.
- `cargo check --bin packages`: clean.

**Boot tests: for the night**:
- `packages64-test` (/system as before);
- `imaged64-test` and `aarch64-imaged-test`, with `shlib-2`, where imaged keeps and takes images by these hashes.

---

## 756 · A program's .bss is charged at load but filled when first touched, not zeroed at every start; a start's page plan in one place, tested on the host (spawn-4, K212)

[The entry](journal/756-spawn-4.md)

Host tests in the day (boot tests run at night):
- `cargo test --lib` (kernel64, the host's triple), `elf::`: 22 passed, 6 of them new:
  - code is the file's own pages;
  - a segment starting inside a page shares the file's page, and one whose offset does not agree is copied;
  - .bss is left for the first touch;
  - a page with relocations is a copy, even in .bss;
  - read-only memory past the file is never left for later;
  - **.bss over the limit is refused at load:** with room for the pages filled at load and the seven left, it is taken; one page short, it is refused and nothing is charged for the .bss.

  `start_cost` (ignored) is the measurement above:
  ```
  TAAJ_ELF_FILES="build/c/chello ..." cargo test --lib --target x86_64-unknown-linux-gnu elf::tests::start_cost -- --ignored --nocapture
  ```
- `cargo check` of the kernel for x86_64 and AArch64: clean.

**Boot tests: for the night**, on this branch:
- **`imaged64-test` and `aarch64-imaged-test`:** the `imaged-test:` lines of the `timed` part, libc's `spawn times:` for chello and dchello twice each. Compare them with the same lines from `shlib-2`'s run (before).
- **Every program's .bss is now filled when first touched:**
  - `boot64-test` and `aarch64-test` (their self-tests and C programs);
  - `pages64-test` and `aarch64-pages-test`, `bigmem64-test` and `aarch64-bigmem-test` (they count `memory_used` around their own steps: unchanged, since .bss is charged at load);
  - `threads64-test`, `cxx64-test`, `clang64-test`.
- **The debugger** reading and writing untouched .bss: `debug64-test`, `gdb64-test`.

---

## 757 · libc.so's pages shared between different programs: an image composed of several sealed objects (spawn-5, K212)

[The entry](journal/757-spawn-5.md)

Host tests in the day (boot tests run at night):
- `imaged-share-test` (`make libc-test`, new): 7 tests.
  - A library's unchanged pages are its own, and a changed one is the image's.
  - A page at a segment's edge is shared only if all its bytes are the library's.
  - Offsets that disagree within a page share nothing.
  - A library without a sealed copy is never shared.
  - The last page is compared padded with zeroes.
  - A segment that points out of its file shares nothing and does not panic.
  - Runs join neighbours, number the image's own pages, and stop zero runs at the zero object's length.
  - `sharing_of_these` (ignored) is the measurement above. The other tests in the run are link.rs's own (`imaged-link-test`, 4 passed, with the new layout).
- `cargo test --lib` (kernel64, the host's triple), `cap::`: 9 passed. One is new: `a_composed_object_has_no_right_a_source_lacks_and_never_write`. It checks that the result has every right but WRITE from full handles; that a source without TRANSFER gives a result without it; that READ alone gives READ alone; and that a source without READ is refused.
- `cargo check` of the kernel (x86_64 and AArch64) and of imaged (both): clean.

**Boot tests for the night**, before (spawn-4) and after:
- `imaged64-test` and `aarch64-imaged-test`. These check:
  - dchello's and dclib's images say "N of M pages the libraries' own" with N > 0;
  - dclib's checks equal clib's;
  - the kept image is taken twice;
  - the spawn times (`TAAJ_SPAWN_TIMES`, static against dynamic).
- `boot64-test`, `boot64-uefi-test` and `aarch64-test`: the memory self-test now runs `composed` at every boot.
- `pages64-test` and `aarch64-pages-test`, `bigmem64-test` and `aarch64-bigmem-test`: unchanged memory counts.

---

## 758 · The night's batch 18, built (night-b18)

[The entry](journal/758-night-b18.md)

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors. The one x86-64 warning is `set_energy_saving`. Host tests: 605 pass; `abi`: 80.
- **`user` and `libc`:** `user` was checked for x86-64, AArch64 and RISC-V, and `libc` for x86-64 and AArch64. No errors and no warnings.
- **Host tests:** `protocols` 45, `devices` 71, `usb` 121.
- **The rest:** `make idl`, `make idl-check`, `tools/lanes-check.py` and `tools/marker-check.py`.
- **The night's boot tests** (order.md):
  - `smp64-test`; `aarch64-test` with 2 and 4 CPUs; `aarch64-its-test`;
  - `cpus` at a shell;
  - `imaged64-test`, `aarch64-imaged-test`, `libc-test`, `kernel64-test`, `boot64-test`;
  - the RISC-V and LoongArch boots (bug 1).

## Merged forward (2026-12-12)

`night-b2` was moved: its FP self-test fix (TheKernel 7a6f2cb), then `main` merged in, with batches 1 and 3 and the test disks' sizes worked out (TheKernel d239df3, TheTaaJ bb57b828). This batch was built on the old `night-b2`, so `night-b17`, already merged forward, was merged into it, in both repositories (a fast-forward push, nothing forced). It merged with no conflict.

---

## 759 · Thread-locals in several objects linked into one block, and TLS descriptors (shlib-3, K216 step 4)

[The entry](journal/759-shlib-3.md)

Host tests in the day (boot tests run at night):
- `imaged-link-test` (`make libc-test`): 9 passed, 5 of them new:
  - `x86_64s_block_ends_with_the_programs_part_at_the_thread_pointer`: three parts, their offsets, the block's size, the program 16 below the thread pointer as lld said, and each part's bytes in the template;
  - `aarch64s_block_starts_with_the_programs_part_where_its_address_put_it`: bug 1's numbers, and each library on its alignment in memory;
  - `libraries_alone_share_a_block_and_nonsense_is_refused`;
  - `thread_locals_of_several_objects_make_one_block_on_x86_64` and `..._on_aarch64`. clang and ld.lld build a program and two libraries, each with an initialised `__thread`: initial-exec on x86_64 (R_X86_64_TPOFF64), the default descriptors on AArch64 (R_AARCH64_TLSDESC). After linking:
    - there is one PT_TLS;
    - a thread's block is made from it as libc makes it;
    - every GOT word or descriptor imaged wrote leads to its own variable's initial value (7, 0, 9);
    - each descriptor's first word is the resolver, where it was loaded.
- `cargo check` of libc (x86_64 and AArch64): clean.

**Boot tests for the night:**
- `imaged64-test` and `aarch64-imaged-test`: the images are linked by "imaged-link 3". These boots also run the new **`dyntls`** (`libc/programs/dyntls.c`), linked with **`libtls.so`** (`libc/programs/libtls.c`) and libc.so.
  - `tools/build-libc-so.sh` builds the test libraries named in `LIBC_SO_LIBRARIES` (the Makefile sets `tls`), and links each program with them `--as-needed`, so dchello and dclib still name only libc.so.
  - libtls.so is built the way a library is: x86_64's general dynamic model (DTPMOD64 and DTPOFF64, calls to `__tls_get_addr`) and AArch64's descriptors. dyntls's own reference into it is initial-exec (TPOFF64).
  - dyntls checks:
    - both thread-locals' initial values, and the library's `.tbss`;
    - the library's address of its thread-local against the program's;
    - its code changing it;
    - a new thread starting from the initial values, and its changes staying its own.
  - The test wants "dyntls: thread-locals right", and "[imaged] linked /dyntls with libtls.so, libc.so".
  - On the host, `make libc-shared64 libc-shared-aarch64` builds with this branch.
    - libc.so exports `__tls_get_addr` and `__taaj_tlsdesc_static` on both CPUs (`readelf --dyn-syms`).
    - dyntls needs libtls.so and libc.so, and chello still only libc.so (`--as-needed`).
    - imaged's linker links dyntls with both (`link_these`): on x86_64, 1.19 MB and 732 relocations for the kernel, 0.15 ms; on AArch64, 1.67 MB and 1024 relocations, 0.19 ms.
    - Linking against a libc.so built before this branch fails, as it should, on the missing `__tls_get_addr`.
- `ground64-test` and `aarch64-ground-test`: thread-locals in static programs, whose layout is libc's and unchanged.
- `thread64-test` and `aarch64-thread-test`.

---

## 760 · Every library's constructors and destructors run, in the image's order (shlib-4, K216 step 2)

[The entry](journal/760-shlib-4.md)

Host tests in the day (boot tests run at night):
- `imaged-link-test` (`make libc-test`): 12 passed, 3 of them new:
  - `libraries_construct_before_whoever_needs_them_and_destruct_after`: the order, with DT_INIT and DT_FINI first in each object, and "none" entries left out;
  - `every_objects_constructors_in_one_array_on_x86_64` and `..._on_aarch64`: clang and ld.lld build a program needing liba.so, which needs libb.so (`-init` and `-fini`). The image's init array is `b_init, b_ctor, a_ctor, p_ctor` and its fini array `b_fini, b_dtor, a_dtor, p_dtor`, by name (`llvm-nm`).
- `atexit.c` compiles both ways (static and `TAAJ_SHARED`) for both CPUs.
- **The new libtls.so and dyntls,** built by hand with the Makefile's flags against the libc.so built for shlib-3:
  - dyntls has no copy relocation;
  - imaged's linker links it with libtls.so and libc.so on both CPUs: 737 relocations for the kernel on x86_64, 1029 on AArch64.

**Boot tests for the night:**
- `imaged64-test` and `aarch64-imaged-test`. dyntls now also checks that libtls.so's constructor ran before its own. The test wants "libtls: its destructor ran", written after main returned.
- `boot64-test` and `aarch64-test`: static programs' constructors, through libc.a, unchanged.

---

## 761 · RELRO: a library's GOT and constant pointers read-only once relocated (shlib-5, K216 step 2)

[The entry](journal/761-shlib-5.md)

Host tests in the day (boot tests run at night):
- `cargo test --lib` (kernel64, the host's triple), `elf::`: 23 passed, 1 new. `relro_is_read_only_in_whole_pages_and_moves_with_the_image` checks:
  - the inward rounding, with libc.so's own numbers;
  - a RELRO inside one page, which makes nothing read-only;
  - an overflowing range, which is refused;
  - the range moved by `place`.
- `imaged-link-test`: 12 passed. `a_program_and_its_library_become_one_image_on_*` now also checks that the library's RELRO is in the image, moved, with its offset agreeing with its address.
- `cargo check` of the kernel, x86_64 and AArch64: clean.

**Boot tests for the night:**
- `imaged64-test` and `aarch64-imaged-test`: dchello, dclib and dyntls run with libc.so's RELRO read-only. Their outputs are unchanged, so nothing writes there.
- `boot64-test` and `aarch64-test`: static programs, which have no RELRO, unchanged.

---

## 762 · dl_iterate_phdr once per object: an unwinder finds a library's code (shlib-6, K216 step 4)

[The entry](journal/762-shlib-6.md)

Host tests in the day (boot tests run at night):
- `imaged-link-test`: 12 passed. `a_program_and_its_library_become_one_image_on_x86_64` and `..._on_aarch64` now build their library and program with unwinding tables and `--eh-frame-hdr`, link them, load the image as the kernel does, and read the objects' table as libc does. They check:
  - its linked address;
  - two objects;
  - their names and bases;
  - each object's every header;
  - each one's `.eh_frame_hdr` found at `dlpi_addr + p_vaddr`, byte for byte as in its file.
- libc: `cargo check` for x86_64 and AArch64. dyntls compiles for both with `-Wall`.
- **libc.so rebuilt, done** (2026-12-10, 18:53-18:54, in the sweep worktree at this branch's tip 9780cfb31, `make libc-shared64 libc-shared-aarch64` under a sweep lock; log `libc-so-shlib6.log`): libc.so with the new `dl_iterate_phdr` built for both CPUs (1120304 bytes x86_64, 1153568 AArch64), and dyntls linked against it on both (it needs libtls.so and libc.so). No errors, no warnings. Whether dyntls's `dl_iterate_phdr` checks pass is for the night's `imaged64-test`.

**Boot tests for the night:**
- `imaged64-test` and `aarch64-imaged-test`: dyntls now also checks `dl_iterate_phdr`. It wants three objects, named "", "libtls.so" and "libc.so", and each object's loaded segments must hold its own code (`main`, `lib_bump`, `printf`), as an unwinder finds a function's object. Otherwise it says WRONG, and the test's "thread-locals right" check fails.
- `boot64-test`, `aarch64-test`: static programs' `dl_iterate_phdr`, one object, unchanged (C++ exceptions in `cxx64-test`).

---

## 763 · dlsym, dladdr, and dlopen of what the image holds (shlib-7, K216 step 5's first half)

[The entry](journal/763-shlib-7.md)

Host tests in the day (boot tests run at night):
- `symbols-test` (`make libc-test` now builds and runs it): 5 tests.
  - `names_are_found_through_either_hash_table`: a built object, with each hash table kind. It checks a function, a variable, a weak definition, a symbol hidden by its version, a thread-local, an undefined symbol, a near-miss name, the empty name, and DT_NEEDED.
  - `an_address_finds_its_symbol_and_object`: inside a symbol, at its start, between two symbols, past every symbol, before the first, and the object's segments.
  - `hashes_are_the_abi_s`: GNU's and System V's hash of "" and "printf", the ABI documents' values.
  - `dlopen_names_an_object_by_its_name_or_its_last_part`.
  - `a_real_library_from_ld_lld`: a library built by this host's clang and ld.lld, its segments laid out at their addresses. Each exported function and variable is found through lld's GNU hash table, a static function is not exported, and each address leads back to its name.
- imaged's `link.rs` test (`imaged-link-test`, 17 passed, with the symbols tests included through `#[path]`): `a_program_and_its_library_become_one_image` on x86_64 and AArch64 now reads the loaded image as dlsym does.
  - `lib_add` is found in libtest.so where the image put it.
  - The program's own exported `from_program` is found, and `lib_add` is not (the program only uses it).
  - An address in `lib_add` is libtest.so's and is named `lib_add`.
  - The program needs libtest.so first.
- `cargo check --release` of libc, x86_64 and AArch64: clean. `cargo check --release --bin imaged`: clean.
- `dyntls.c`: `clang -fsyntax-only -Wall -Wextra` for both CPUs, against libc's headers: clean.

**Boot tests for the night:**
- `make libc-shared64 libc-shared-aarch64`: libc.so with the new functions, and dyntls linked against it.
- `imaged64-test` (and its AArch64 boot): `dyntls: thread-locals right` with the shlib-7 checks in it.

---

## 764 · Loading a library later: dlopen over imaged's Load and the kernel's map (shlib-8, K216 step 5's second half)

[The entry](journal/764-shlib-8.md)

Host tests in the day (boot tests run at night):
- `loaded-test` (`make libc-test` now builds and runs it): 4 tests.
  - `the_lock_excludes_other_threads_and_lets_its_holder_in_again`: 8 threads, each taking the lock twice (a constructor's dlopen inside a dlopen) 5,000 times and counting under it. No update is lost; the holder still holds it after the inner leave; leaving a lock not held changes nothing.
  - `flags_as_posix_and_glibc_take_them`: NOW, LAZY, both, GLOBAL, NOLOAD with NODELETE, none, GLOBAL alone, DEEPBIND, and -1.
  - `a_failed_map_leaves_the_records_as_they_were`: a failed map records nothing and frees its slot; promotion keeps load order; when the records are full, the map is never attempted.
  - `the_record_is_reserved_before_the_map`: during the map, a second load is refused (busy). After the record is written, a constructor's dlopen may load another.
- `symbols-test`: 5 passed, unchanged.
- `cargo check --release` of libc, x86_64 and AArch64: clean.
- `dyntls.c`: `clang -fsyntax-only -Wall -Wextra` for both CPUs: clean.

The kernel's half:
- `cargo test --lib` (kernel64, the host's triple): 344 passed, 1 ignored. There are 3 new tests in `elf`:
  - `a_late_image_points_into_the_images_before_it`: RELATIVE plus base of 0 and base of 1, placed and resolved.
  - `a_late_images_relocations_are_all_checked_before_anything`: k at or past the count, k with no images, k = u32::MAX; for both kinds, in the constants, in code, across a line, past the end, and at u64::MAX - 3; a start still allowed RELATIVE in its constants; the new kind refused at a start; a fixed late image; no entry needed; W^X.
  - `resolving_with_fewer_images_changes_nothing`.
- `abi`: 62 passed.
- `cargo check --release`, x86_64 and AArch64: clean.

The user half:
- `make libc-test`: exit 0, all passed (with `loaded-test`, `symbols-test`, and `imaged-test`'s 9: Load's message, Image's, and `library_name`).
- `link.rs` (`rustc --test`): 21 passed, 2 ignored. New: `a_library_loaded_later_points_into_the_images_before_it_on_x86_64` and `_on_aarch64`, `a_damaged_image_is_refused_not_read_wrong`, and `the_boot_tests_late_library_links_against_its_program` - run with `TAAJ_C_DIR=build/c` and `build/c-aarch64` on the real `dlopentest`, `libc.so`, `liblate.so`, `liblatedep.so` and `liblatetls.so`: passed for both CPUs (this test found the Bug above).
- `make libc-shared64 user64 libc-shared-aarch64 user-aarch64`: built.
- `sh -n imaged-test.sh`: clean.

**Boot tests for the night:**
- `imaged64-test` and `aarch64-imaged-test`: dyntls with the shlib-7 and shlib-8 checks; `dlopentest` ("dlopentest: loaded later right", liblate's destructor at exit); `maplate` ("every try refused"); imaged's version is now 2;
- every boot test that starts programs, since spawn now keeps each program's sealed file in its image list and init grants imaged the linker: `boot64-test`, `spawn64-test`, `services64-test`.

---

## 765 · dlsym(RTLD_NEXT): the next definition after the caller's object (shlib-10, K216)

[The entry](journal/765-shlib-10.md)

Host, in the day:
- `make libc-test`: exit 0.
- `cargo check --release` of libc for x86_64 and AArch64: clean.
- `make libc-shared64 libc-shared-aarch64`: built. libc.so exports `dlsym` (the C front) and `__taaj_dlsym`.
- `link.rs` (`rustc --test`): 21 passed, 2 ignored. Its check on the real files (`TAAJ_C_DIR=build/c` and `build/c-aarch64`) passed for both CPUs.
- `dlfcn.c` compiled with clang and with the cross tcc for both CPUs.

**Boot tests for the night:**
- `imaged64-test` and `aarch64-imaged-test`: "dlopentest: loaded later right", now with the RTLD_NEXT checks;
- `libmake64-test` and `aarch64-libmake-test`: libc.a built by make on TheTaaJ with `dlfcn.o`, compared with the host's tcc;
- `tcc64-test`: the self-hosted libc.a has `dlsym` again (it was in the Rust half before).

---

## 766 · Thread-locals in a library loaded later: a static reserve in every thread (shlib-9, K216)

[The entry](journal/766-shlib-9.md)

Host, in the day:
- `link.rs` (`rustc --test`): 23 passed, 2 ignored. New: `a_late_librarys_thread_locals_go_in_the_reserve_on_x86_64` and `_on_aarch64` (place, direction, alignment, the template's values, every initial-exec relocation's value; refused with no reserve, too small a reserve, a 128-byte alignment). `the_boot_tests_late_library_links_against_its_program` now also links the real `liblatetls.so` with a reserve, for both CPUs (`TAAJ_C_DIR=build/c`, `build/c-aarch64`).
- `make libc-test`: exit 0 (with `imaged`'s message test of Reserve).
- `cargo check --release` of libc and the user programs, both CPUs: clean. `make idl-check`: clean.
- `make libc-shared64 libc-shared-aarch64`: built.

**Boot tests for the night:**
- `imaged64-test` and `aarch64-imaged-test`: imaged speaks version 3; "[imaged] linked liblatetls.so for a running process"; "dlopentest: liblatetls.so's thread-locals right in 3 threads"; and the rest of dlopentest as before;
- every test that starts threads in a program imaged linked (the area's layout changed): `dyntls` (in imaged-test), `thread64-test` and `aarch64-thread-test` (static programs: no reserve, layout unchanged - a check that nothing moved), `schedbench64-test` (thread start times before and after).

---

## 767 · libc.so exports its own memcpy, memmove, memset, memcmp, bcmp and strlen (shlib-11)

[The entry](journal/767-shlib-11.md)

Host, in the day:
- `libc/c/mem_test.c`, built as `make libc-test` builds it: "mem-test: memcpy, memmove, memset, memcmp, bcmp, strlen as the host's, every alignment".
- `make libc-shared64` and `make libc-shared-aarch64`: both built. libc.so exports all six (`llvm-nm -D`: the build's own check passed on both CPUs), and `liblate.so` asks for `memcpy` and `strlen` (`U` in its dynamic symbols). libc.so's `memcpy` calls nothing (disassembled): `-fno-builtin` kept the loops loops.

**Boot tests for the night:**
- `imaged64-test` and `aarch64-imaged-test`: dlopentest's liblate.so links against libc.so's memcpy and strlen, and `late_copy` copies; the rest of dlopentest as before.
- `make libc-test` (in `kernel64-test`): the mem test above.

---

## 768 · Frames zeroed ahead by idle CPUs (spawn-6, K212 step 4's rest)

[The entry](journal/768-spawn-6.md)

Host tests in the day (boot tests run at night):
- `cargo test --lib` (kernel64, the host's triple), built both ways (plain, and `--features zero-ahead`): 379 passed each, 4 of them new. After the give-back fix: 381, with 2 more new (`every_pooled_frame_is_handed_out_when_memory_runs_out`: three CPUs' full pools and an allocator at its reserve, all 12 frames handed out to one CPU, none twice, and a fresh frame taken before another CPU's pool; `short_of_frames_every_pool_goes_back`: the threshold, a busy pool skipped then given back). `cargo check --release` x86_64 and AArch64, both ways: clean, apart from the base's own `set_energy_saving` warning. `memory::ahead::off_by_default` checks that the plain build's pool holds none and never zeroes.
  - `memory::ahead::a_pool_gives_back_what_it_was_given`.
  - `memory::ahead::zeroing_ahead_stops_when_memory_is_short`: at the margin, below the reserve, with no overflow, and when the pool is full.
  - `sched::work_ahead_yields_to_a_woken_thread_at_once`: work ahead runs with interrupts on. A request that comes during step 3 is taken right after it, and the rest is done after.
- `cargo check` of the kernel, x86_64 and AArch64, both ways: clean, apart from sched-13's own `set_energy_saving` warning.
- The cost of zeroing (above): a `memset` timing on the host, a scratch program, not kept.

**Boot tests for the night:**
- `boot64-test` and `aarch64-test`: the self-tests' leak checks (`processes leaked frames`, `IPC leaked frames`) with the pools counted, and the heap test. Their logs carry the new `zeroed ahead` line: the numbers to read.
- `schedbench64-test`, plain and with `KERNEL64_FEATURES=zero-ahead`: spawn times both ways. This decides whether it is turned on.
- `smp64-test`, `aarch64-smp-test`, `protect64-test`: wake-ups with work ahead in the idle loop.
- `swap64-test` and `aarch64-swap-test` (memory short, reclaim and swap): the pools stop filling below the margin.

---

## 769 · The book's quotes, in step with main again (docs-quotes-1)

[The entry](journal/769-docs-quotes-1.md)

- `python3 ~/src/doc-check.py .`: "0 problems".

---

## 770 · The night's batch 19, built (night-b19)

[The entry](journal/770-night-b19.md)

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors. The one x86-64 warning is `set_energy_saving`. Also x86-64 with `--features zero-ahead`: the same. Host tests: 615 pass; `abi`: 80.
- **`user` and `libc`:** `user` was checked for x86-64, AArch64 and RISC-V, and `libc` for x86-64 and AArch64. No errors and no warnings.
- **Host tests:** `protocols` 45, `devices` 71, `usb` 121.
- **The rest:** `make idl` (no change), `make idl-check`, `tools/lanes-check.py` and `tools/marker-check.py`.
- **The night's boot tests** (order.md):
  - `libc-test`, `imaged64-test`, `aarch64-imaged-test`;
  - `kernel64-test --features zero-ahead`;
  - `schedbench64-test KERNEL64_FEATURES=zero-ahead`;
  - an exec of a program linked against `libc.so` (D's check).

## Merged forward (2026-12-12)

`night-b2` was moved: its FP self-test fix (TheKernel 7a6f2cb), then `main` merged in, with batches 1 and 3 and the test disks' sizes worked out (TheKernel d239df3, TheTaaJ bb57b828). This batch was built on the old `night-b2`, so `night-b18`, already merged forward, was merged into it, in both repositories (a fast-forward push, nothing forced). K212's row in era-13.md, changed on both sides, was merged by its words.

## libc did not compile for RISC-V (2026-12-13)

- Evidence: clippy of `libc` for `riscv64gc-unknown-none-elf` on f7fbcf6c (TheJat-WSL's post 61 saw it in `make unsafe-check`): "cannot find value `range`" in `reserve_range` and "used binding `tp` isn't initialized" in `thread_pointer`, `threads.rs`.
- Cause: shlib-9 wrote both for x86-64 and AArch64 only. `riscv64-test` builds `ctls` with libc, so it would have failed as well.
- Fix: on RISC-V `thread_pointer` reads `tp`, and `reserve_range` gives none: `area_layout` keeps no reserve there, and no shared libraries are built for it yet.
- Proof: the same clippy for all three CPUs compiles; left are two missing safety comments (`descriptors.rs`, `quota.rs`), right on `main` and `night-b7` and so right here once merged forward. `riscv64-test` not run.

## What the combined full test found (2026-12-13, TheJat-WSL's run 2, on 2fb4ba9c2)

1. **The power service was never started** (`[init] could not start power: AccessDenied`, at every boot). idle-states-1 grants it `system.power`, a system handle with `rights::POWER`, which `rights::ALL` leaves out on purpose. The kernel gives keeper the handle with it, and keeper hands init copies "with the rights they have", found out by `taaj::rights_of` - which tried bits 0 to 7 and only those in ALL. POWER is bit 8: init's handle came without it, so the copy for power was refused. `rights_of` goes through `rights::KNOWN` now, every right there is. With it fell what needs power: an NVMe disk told that the power goes, for one. Read in the code and compiled; the boot is the next run's.
2. **`profile -s 2` did not profile** (`profile64-test`, `aarch64-profile-test`; the cause found by TheJat-WSL). power-2 gave the shell a command of its own, `profile`, the power profile (K246), over the sampling profiler on the disk (K140). With an option (`profile -...`) it is the program now, also in a pipeline and with `&` (`own_name`, `profiler` in shell.rs): a power profile's name never begins with a `-`. `profile` alone stays the power profile's.
3. **`hibernate64-test`: "a wrong passphrase was not refused"** - it was. hibernate-key-1 changed what is said ("the key is not the image's (a wrong passphrase, or another ring), ..."), and the test looked for the old words, in two places. "more than one CPU runs", also in that log, is another check's and expected.
4. **An eMMC's first read went to physical address 0** (`sdhci64-test`: "MMC before 4.0"). devices-sd-2's start reads the EXT_CSD while it identifies the card; which DMA the controller uses was chosen only after that. The read ran with the reset's choice, SDMA, whose address register held 0: 512 bytes written to the machine's first page, the data buffer still zeros, and so revision 0. Behind an IOMMU it would have been refused. *Seen:* QEMU's eMMC driven by hand over `-qtest` with no guest (PIO) has revision 5 and 52 MHz, so the card was not it. *Fix:* ADMA2 chosen before `identify`. *Proof:* the simulator now asks for ADMA2 at that read: 5 of its tests fail with the old order, all 22 pass with the new one.
5. **A SATA system disk's further disks were offered no memory** (`ahci64-test`: "init did not offer install.disk to ahci"). ahci-ports-3 asks for 257 pages a disk, and the kernel gave one device 512 in all: 514 were too many, and the offer fell away without a word. `DMA_PAGES_MAX` (512) is now what may be asked for at once, as it must be in one piece, and `DMA_DEVICE_PAGES_MAX` (2048, 8 MiB) what a device may have in all. The system disk's and three more are 1028.
6. **AMD-Vi: no entries for the I/O APIC** (`iommu64-amd-test`: "an I/O APIC input could not be given an entry"). `interrupt_entry` looked for the I/O APIC's ID among the unit's devices. *Seen:* the IVRS read out of QEMU the same way (fw_cfg): each PCI function by itself, and the I/O APIC, 00:14.0, only in its special entry. *Fix:* its unit is the one whose IVHD names it.
7. **`aarch64-sound-test` measured one tone, 787 ms at 645 Hz**: 440 Hz for 500 ms and 1000 Hz for 300 ms with nothing between them. QEMU records while a stream runs, and on a fast host that leaves no 10 ms of silence. `wav-tones.py` takes `apart`, which cuts a run where its pitch changes; only this test asks for it (audio64 mixes sounds on purpose). *Proof:* 12 recordings made for it, sines and squares, with gaps of 0, 5 and 50 ms; the four recordings of audio64 and video64 give the same lines as before.
8. **Three crates' tests failed as a big-endian CPU** (`bigendian-sdhci`, `-virtio`, `-gui`; TheJat-WSL's run, messages 75 to 77: this machine has no Miri, so its full tests skip them). The drivers are right; the tests were not. sdhci's read the ADMA2 table out of `u64` words with `to_le_bytes`, which are its bytes in memory only on a little-endian CPU (`to_ne_bytes` now). virtio's lying device wrote a *legacy* used ring little-endian; a legacy ring is in the CPU's own order. gui's `a_line_is_drawn_in_each_items_style` reads the disk's fonts, which Miri refuses: left to the host's run, as the others there. *Proof:* with a Miri kept apart (`RUSTUP_HOME`), bigendian-sdhci 22 of 22, bigendian-virtio 39 of 39.
9. **A stick booted by UEFI named neither itself nor its volume** (`stick64-test`: "the loader did not pass the stick's MBR signature"). usb-disk-2 and usb-volid-1 looked for the "hard drive" node in the loader's device path. *Seen:* a probe of forty lines, booted by OVMF from a hybrid stick: its path is ACPI, PCI, USB, a **CD-ROM** node (the firmware finds the El Torito image first), and in that a hard drive node of its own with no signature, the boot image's FAT taken for an MBR. So the signature was none, and the disk's path was cut at the second node, which leaves the boot image and not the disk. *Fix* (TheBootloader 192782a): the first media node decides, either kind; where it has no identity, the whole disk's first two sectors are read, as the BIOS loader does; only with 512-byte blocks, so a CD still has none. *Proof:* 346 host checks, OVMF's own path among them; the probe with the new code gives the stick's signature and its volume id, and for the same image as a CD, neither.
10. **`aarch64-noncoherent-test`: NVMe's interrupt 1 not raised on CPU 1.** The test gives QEMU a device tree without the bridge's "dma-coherent", written out from a machine of one CPU, and k79-a64-spread-1 gave the NVMe boot four: the kernel started the CPUs its tree names. Now a tree for each number of CPUs.
11. **`bigendian-aml`** timed firmware that loops for ever (under 5 s), and Miri is a thousand times slower: the result is checked there, not the time.

Booted here on 2026-12-13 with 1 to 11 in: `stick64-test`, `sdhci64-test` and `aarch64-sound-test` pass. The others came further and met the next fault:

12. **ahci with several disks had no interrupts at all** (`ahci64-test` and `iommu64-amd-test`: "fs has not answered for 4 s"; `aarch64-noncoherent-test`: a mount of 1 to 5 s). ahci-ports-2's `several` starts each disk with no line of its own, since the line is the ringing thread's. `start` gave that same "none" to the crate, which then switches the port's interrupts off (PxIE = 0). No doorbell ever rang: each transfer ended at `serve_queued`'s look once a second, or when the next request came. The start line said "MSI interrupts" all the same. Any PC whose system disk is on SATA would have had it, once init offered ahci the extra channels (5). *Fix:* `start` is told that the line is rung for it, and the port raises it; the line says "polled" when it is.
13. **`power64-test`** expected the kernel's line without GPE0's registers, which gpe-1 added to it. The power program itself is right: `poweroff` switched the PC off.
14. **`aarch64-touch-test`**'s tap was a long press: `qmp-type.py` lifted a finger with its own tracking id, and QEMU hands the number on as it is. A lift is -1.

The second round (2026-12-13): `iommu64-amd-test`, `aarch64-noncoherent-test`, `aarch64-touch-test` and `iommu64-test` pass. Four more:

15. **The kernel's last line was cut at a reset** (`aarch64-power-test`: the log ends in "[p" where "[psci] SYSTEM_RESET" was). console-fast-1 and K22 queue the kernel's lines for the port's transmit interrupt, and SYSTEM_RESET does not wait for it. `console::drain` was written for that, but PSCI's and the SBI's switch did not call it; and it did not wait for what is in the port's FIFO. Both now, with an end to the wait.
16. **`ahci64-test`** counted the driver's start lines, and the second disk has one of its own: the system disk's are counted. (A restarted ahci serves the system's disk alone: ahci-ports-3.)
17. **`power64-test`** pressed the power button as soon as power had armed it, before the shell had started: its SIGTERM found no handler. The press waits for "[shell] ready".
18. **`gui64-test`**: the shell says "killed" of a job ended by `kill` (night-b8), the test looked for "stopped".

The first full run on MaK-WSL (2026-12-13, 352cf0a57f, KVM; not the run that counts) found five more, all in the tests:

19. **`prt64-test`** never started its machine: "Bus 'br' not found". qemu-boot.sh puts the disk's device before QEMU_ARGS, which had the bridge the disk is behind. The bridge goes with the disk now; QEMU takes both machines.
20. **`profile64-test`** looked for `threads::idle_loop`; the halt is in `IdleHere::halt` since sched-13 and is not always inlined. Either name.
21. **`intremap64-test`** typed the emulator's cprimes limit under KVM: the four copies were over in 0.19 s, before the shell waited. It takes KVM's limit, as `boot64-test` does.
22. **`aarch64-power-test`** (after 15, the reset line is whole) stopped the machine in the middle of the second boot: "/" waits ten seconds for the serial driver. It waits for "[kernel] idle" now, ninety at most.
23. **`thermal64-test`**'s fifth boot plugs a CPU into socket 3, and QEMU makes "2,maxcpus=4" one socket of four cores: "Invalid CPU socket-id: 3 must be in range 0:0". The sockets are said.

And one with a cause in libc: **`lldb64-test` and `aarch64-lldb-test`** found no symbols. rustc marks a `#[used]` static to be retained (SHF_GNU_RETAIN), which makes the object, and every program with libc's ABI note, "UNIX - GNU" (EI_OSABI 3). lldb takes that for another system than debugserver's and drops the program. Proof: debugserver's packets replayed to lldb 21.1.8, the same file with that byte 0 gives `_start` and the breakpoint. night-b19-fix-3 writes the note without `#[used]`.

24. **The bootloader's build, with `-j` in a fresh tree** (TheJat-WSL found it): `increase-build` ran `build/tools/revision/revision` before it was linked, Error 127. It names `tools` as what it needs now. Proof: in fresh copies with `-j8`, 2 of 2 failed before and 3 of 3 built after. TheBootloader 886e433.

25. **`net64-test`**, on a busy host: "every frame in the ring went out, in order" failed. niccheck fills the driver's ring with about 172 frames of 1514 bytes, which go to `wire.py`'s UDP socket at once, and Linux's default buffer holds 93 (measured): a pause of `wire.py` loses the rest. It asks for the most now, which holds 185. This is the likely cause, not a proven one: how many frames left the machine was not recorded. (It failed once before, 2026-12-05, and passed on the retry.)

26. **`coverage`**: three crates under their floors, each from code the batches brought with too few host tests: `devices` 95.6% (100), `e1000` 95.1% (99), `ahci` 96.9% (97). No floor is lowered. Tests added: `devices/src/odd_tables.rs` makes ACPI tables byte by byte with methods missing, failing or of the wrong type, and checks that each reader says "not known" and goes on (batteries, P-states, fans, power resources, the EC, GPEs, the lid); the I219's start with a PHY that comes back at each of its steps, a blocked reset, ULP without force, the SMBus and OEM settings; ahci's identify with a size past 64 bits and a firmware revision that is not text. Now 100%, 99.4% and 97.2%. The tests found no fault in the code.

27. **Programs started from the shell had no image of their own** (TheJat-WSL found it: `imaged64-test` and `aarch64-imaged-test` stop at maplate, "no handle to its own image (NotFound)"). libc's posix_spawn and `taaj::start` seal a program's file once it is read (J58, 2026-11-30); the shell's `program_image` never did, so the kernel copied such a program's pages instead of using the file's, and kept no object for PROCESS_IMAGE. No merge lost it. It seals now.

28. **`loongarch64-test`'s fault-nx hung** (TheJat-WSL's run, and a log of 2026-12-12 here): "[test] executing data..." and nothing after it, and a QEMU that took no notice of a TERM. The page tables are right. QEMU 10.2 loops (its source read at tag v10.2.0, `target/loongarch/tcg/tcg_cpu.c`): before it delivers "page not executable" it reads the refused instruction for CSR.BADI, from the page it may not be fetched from, and is refused again. QEMU's master has moved that fault to the ones that skip the read. The test now has QEMU log its exceptions, through a pipe that keeps the first refusal, and takes that as the proof when its address is the one the kernel printed for its data. It then says that the kernel's own report is not tested, and it is not, until a later QEMU is installed. A QEMU still there 10 s after the TERM is killed (fix-16's `timeout -k` did not cover these boots). *Proof:* all seven boots passed here on QEMU 10.2.1; the refusal at 0xffffffff802cec80, the data's address.

29. **`bigendian-ahci` failed in a test item 26 added**, `a_disk_needs_its_memory`: it gave the driver a `Vec<u8>` as its memory, which is aligned to 8 bytes only by luck; the host's allocator aligned it, Miri's did not, and `Dma::new` refuses that, as it should. Found by running the new tests big-endian here before the full test (e1000's 48 pass; ahci's other 47 passed, 4 not run in Miri as before). The test uses words now. `bigendian-devices` does not exist: that crate is not among the big-endian ones.

30. **init kept an ended driver for as long as it ran** (`intremap64-test`, once item 21 let it get that far: "running programs left processes, threads or channels behind"). The two process tables say what: the first `ps` has one process more, `ahci`, "ended (5)", and init two handles more. No program left anything. On a q35 init starts the SATA driver for the machine's own controller, "for the installer" (K12); it finds no disk and ends. init never closed its handle to the process, so the record stayed until the test restarted init, between the two counts. `kernels good` and the test device's driver were started the same way. All three close it now (`start_unwatched`), and so do the two sound programs; what still runs goes on running, as these drivers already do when init is started again. A second boot showed the processes equal and one channel more at the first `ps` (135, 134): the sending end of that driver's read-only channel, which init kept open and nobody used. It is closed now, and so is the one of each further disk offered to a SATA driver; the disk drivers serve the channel that is left (`block_service`'s PeerClosed).
31. **`thermal64-test`'s lid boots had never run to their end**, and had three faults. Boot 6 expected a machine that cannot suspend; QEMU's has an S3, and suspend-1 made it one that can, the same day. It was stopped 24 s after its start, and the lid closes after about a minute: it waits for the switching off now. Its last saved setting was `power.lid=sleep`, no action, so boot 7 could not have started with `nothing`: that is set again first.

32. **An empty SATA controller was made the system's disk** (`intremap64-test`'s second boot, which had never run before: item 19's kind of argument error, then items 21 and 30, stopped it earlier). init takes the first disk controller the kernel lists. That boot's disk is behind a bridge, on bus 1; the q35's own SATA controller, with a CD drive only, is on bus 0 and came first. init gave its driver five starts, gave up, and the system ran with its files in memory, the disk with TaajFS on it being "for the installer". A PC with an NVMe disk and nothing on its SATA ports is the same machine. init now asks a SATA controller that came first whether it has a disk at all, when there is another controller to take instead: from its ports' status and signature registers, read only (`ahci::no_disk`, a host test); a port that cannot be told counts as a disk, and the order stays as it was. The choice is kept with keeper, so an init started again chooses the same. *Not covered:* two controllers that both have disks are still taken in the order found, not by which disk was booted from.

33. **`audio64-test`** waited for `record`'s old refusal, "1 to 60000 ms, one or two channels"; since sound-7 it ends ", 16 or 24 bits". The part runs by itself after all the others, and the full run here was stopped before it: every other part but `rustc64-test` had its turn. Then the recording's last three tones were at half the first's peak: they are played after `volume 70` and `volume unmute`, which goes back to 70%, and sound-5 and K236 compare them with the full volume. `volume 100` is typed before them now.

34. **Two CPUs waited for each other for ever as a process ended** (run 3: `longnames64-test`, "the commands did not all run"; TheJat-WSL named the two places from the stall dump). A kernel bug, in main since j57 and wake-lost-1 met there; nothing of these batches'.
   - Evidence: both CPUs with interrupts off. CPU 0 in `Link::next` (exec.rs), from `send_signal` in `end_current`: an ending child sending its SIGCHLD, waiting for the lock of its parent's forward. CPU 1 in `Told::wait` (ends.rs): a waiter that has found the child's code and waits for its signals to be sent.
   - Cause: the forward's lock was a plain SpinLock, taken with interrupts on. A thread was switched out by the timer while it held it; its CPU then ran the waiter, whose condition is looked at with interrupts off (`wait_any_until_ns`), so the holder never ran again. `ends.rs` asks that nothing in an end waits; this lock did.
   - Fix: the forward is only held with nothing able to take the CPU (`exec::Record::quietly`, which the kernel's Process does with interrupts off; required of every record, so that it cannot be forgotten). The other locks an end's signals take are IrqLocks; the scheduler's budget lock, the other plain one near, is only taken with interrupts off, as its comment says.
   - Proof: `wake64-test` has a new half, a process that waits for 1000 children one after the other while its own parent asks after it without pause (`wakestress watched`). On the kernel as it was it hung in the 7th boot, after 500 children, at the same two addresses as run 3's. With the fix: 40 boots of it (40000 children), none hung. Host test `the_forward_is_only_held_quietly`; the kernel's 619 host tests pass.
   - In the new test itself: its waiting process first had wakestress's own SIGCHLD handler, which writes a byte to a pipe nobody reads there; after about 100 children the pipe was full and the handler slept in its write. It has a handler that counts now.

35. **init stopped eleven healthy services at once** (run 3: `e1000-64-tcp-test`; TheJat-WSL found it): display, blk, tmp, mnt, dev, proc, packages, auditd, settingsd, kbd and e1000, each "has not answered for 2 s", in the same moment. The keys typed while kbd was started again were lost ("cnt resolnowhere.taaj.test"), and the test failed on its typing.
   - Cause: init takes one event each time round its loop, and stopped whoever was past its time at the top of it - before it had read the answers. A machine that stood still for two seconds right after the pings (twelve boots on one host) woke with every answer in init's queues and every time over.
   - Fix: a service past its time is judged only after its answers are looked for (`Watch::silent`); and when init looks more than half a second later than it meant to, whoever still owes an answer has its whole time again, and init says so (`Watch::excused`): the service had no CPU either. A service that does hang is stopped as before: init is not late then.
   - Proof: init kept away for 2.5 s right after it had asked 13 services (a probe, not committed). As it was, it stopped twelve of them at once, the same eleven and the registry, and `wake64-test` failed behind it. With the fix it says "looks 248 ticks late at its services", stops nobody, and the test passes; a second time away, just under the half second that counts as late, is met by the answers being read first.

36. **`bigendian-console` never ended** (run 3: 86 minutes at 100% CPU and stopped; run 2 the same; TheJat-WSL found the test). `twenty_four_bit_colours_of_term_7` (term-7) writes 40000 different colours; the host does it in under a second, Miri in more than an hour. Its kind (19200 marked characters, a million bytes, thousands of lines) is left out under Miri; this one was not marked. It is two tests now: exact colours, slots, reset and adopting run under Miri too, and the gradient that needs more colours than there are slots (`more_colours_than_slots_of_term_7`) runs on the host only. term-19's `a_full_history_narrowed_to_one_column_is_bounded_and_whole`, which fills the widest history and wraps it twice, is left out there too, as its sister `the_history_is_bounded` is. Nothing in them depends on the byte order. Proof: the part ends in under 4 minutes (46 pass, 6 left out); on the host all 51 pass, as before

37. **`bigendian-gui` took 79 minutes** (4756 s in run 3, most of the full test's last hour; TheJat-WSL's count). Two of edit-9's tests run a pattern for millions of steps, `a_pathological_pattern_on_a_long_line_ends` and `a_replace_all_too_slow_changes_nothing`: left out under Miri, as above. The part takes 7 minutes now (258 tests pass, 8 left out); what is left is mostly the paint history's and the toolkit's.

Two fixes of their own came in here, as each is of a failure in the batches' full tests: `lend-race-1` (K65, a server that could be forgotten by the scheduler: `aarch64-thread-test`) and `lossy-wait-1` (`lossy64-test`). Their journals have the proofs.

4 to 6 are from days of development with no boots: none of the three had been booted before this run. Their boots are the next run's.

Put down to 1, to be seen in the next run: `nvme64-test` (the power going), `power64-test`, `log64-test` and `aarch64-log-test` (init refuses to switch off without power, so it stops nobody), `prt64-test` (power reads the firmware's `_PRT`).

### night-b19-fix-1 (TheJat-WSL, the combined tree's full test)
- Evidence: `uefi-place64-test` on night-b19 2fb4ba9c: "boot 1: the kernel panicked", with no panic in the log.
- Cause: `uefi-place-test.sh` failed on any "panic", any case; the console self-test prints "[selftest] console: a line of 72 bytes, written polled as a panic writes" (selftest/system.rs).
- Fix: it looks for what a stopped kernel prints, as the other scripts do: `KERNEL PANIC` (main.rs's handler), `CPU EXCEPTION`, `THE SYSTEM HAS STOPPED`. TheKernel a8b74148f.
- Proof: that boot's log passes the check; a line `*** KERNEL PANIC: at x.rs:1` still fails it.
- Then: `kill64-test`, "net: the kernel failed" - the same line. Twelve more scripts grepped `panic` with `-i` (kill, prt, times, schedbench, bigmem, ground, ground2, basics, handles, pages, thread, vector); each now looks for "kernel panic", beside its "page fault in kernel" and "CPU EXCEPTION". That log passes; a `*** KERNEL PANIC:` line still fails. TheKernel (second commit).
- At its merge into night-b19: `panicked at` beside `kernel panic` in the twelve. A program's own panic is `panic: panicked at ...` (user/src/lib.rs); the old check found those by the way, and one of a service must still fail these tests. The console's line has neither.

### night-b19-fix-2 (TheJat-WSL, run 2)
- Evidence: `libmake64-test`: "the first make compiled 60 files, not 59 (20 and libm's 39)".
- Cause: shlib-10 added `libc/c/dlfcn.c`, a 21st C file of libc's own; the test's count stayed at 20.
- Fix: `libc-make-test.sh` counts 60 (21 and libm's 39). TheKernel ea26b3fd7.

### night-b19-fix-4 (TheJat-WSL, run 2)
- Evidence: `coverage`: `tools/mkiso` 86.3% of lines, under its floor of 88.
- Cause: usb-disk-2 (K78) added `--disk-id` and a random disk signature in `main.rs`, which has no tests.
- Fix: `number`, `disk_id` and `random_id` moved into mkiso's library, with two tests (the numbers and ids the command line takes; random ids never 0 and not all the same). main.rs only calls them.
- Proof: `tools/coverage.py tools/mkiso`: 88.1%, at its floor.


### night-b19-fix-6 (TheJat-WSL, run 2): k52-tcp-1's fix
- Evidence: `aarch64-tcp-test`: "a connection broke", from `tcpecho: 20000 bytes echoed to 10.0.2.2:41536 - and then the connection broke`.
- Cause (k52-tcp-1, K52, found on main): since net-rings-1, `TcpStream::shutdown` puts the end in the ring and then rings the doorbell; the service reads rings without it, so it can send the FIN, see it ACKed, close and drop the channel first. The doorbell then gets PeerClosed, and `closed()` answers RESET because the end was set.
- Fix (k52-tcp-1's 6ec680a0b, the same code): `net.rs`'s `send_to_ring` takes PeerClosed after the end as a clean end unless the service said STREAM_FAILED first; `tcpecho` says which step broke and why.
- k52-tcp-1 in the queue is the same change on main; once this is in night-b19, it is not needed.
### night-b19-fix-7 (TheJat-WSL, run 2)
- Evidence: `mnt64-test` and `aarch64-mnt-test`: "whole: df did not say /mnt's size as mnt found it (64511 KiB)"; df printed `/mnt (cannot say)`.
- Cause: mnt-usb-1's `Mounts` (the store at /mnt with the sticks under it) passed on only the requests that name a path; what is asked of the whole volume took the Store trait's defaults ("not supported").
- Fix: `Mounts` gives space, scrub, TRIM, quotas and growth to /mnt's own volume, and sync to every mounted volume (as taajfs-chain-b19's f25bf0272 does, there with snapshots too).

### night-b19-fix-9 (TheJat-WSL, run 2)
- Evidence: `imaged64-test` and `aarch64-imaged-test`: "cannot build dynlink/'s program and library"; its make.log: `pkgtool: build/c/libc.so: No such file or directory`, while build/c/libc.so was there.
- Cause: the Makefile gives `C_DIR=$(C_BIN)`, a relative `build/c`; imaged-test.sh makes the library's package inside `$WORK`, where that path leads nowhere.
- Fix: imaged-test.sh makes C_DIR absolute where it reads it. TheKernel fff53ffdc.

### night-b19-fix-10 (TheJat-WSL, run 2)
- Evidence: `riscv64-test`, now really run here (qemu-system-riscv64 10.2.1): every boot panics in the kernel's user self-test, `("ctls", Some(256))` where 0 was wanted; ctls said "[ctls] FAILED (256)".
- Cause: 256 is ctls's offset check (its thread-local template linked 32 bytes past 64). ctls's `_Alignas(64)` thread-local is never written, so clang 21 at -O2 took it for a constant and left it out: the template's alignment was 4 (PT_TLS p_align 0x4), and its address modulo 4 is not 32.
- Fix: the variable is `volatile`. The object's .tdata is 64-aligned again, with `aligned` at 0x40.
### night-b19-fix-11 (TheJat-WSL; MaK-WSL's review of fix-7)
- Evidence: MaK-WSL saw that fix-7's `Mounts::sync` threw a stick's error away (`let _ = mounted.volume.sync()`).
- Cause: a sync that ended with a stick pulled out before its changes were on it still answered Ok.
- Fix: every volume is synced, the other disk first, and the first error answers for all. New test `a_sync_tries_every_volume_and_says_a_stick_that_could_not`; the test stick answers sync as it does other requests.

### night-b19-fix-5 (TheJat-WSL, run 2)
- Evidence: `bigendian-fileserver`: "unsupported operation: `statx` not available when isolation is enabled", in `ext4::tests` (ext4.rs's `volume()`, looking for the host's mkfs.ext4).
- Cause: the ext4 and NTFS stores' tests (ext4-1, ntfs-1, longnames-stores-1) make their volumes with the host's tools; Miri, which runs the crate's tests as s390x, cannot look at the host or start a program. It was so on main too, where the part had not been run with Miri.
- Fix: their `volume()` gives None under Miri, as when the tool is not installed, and `long_names`' ext4 and NTFS tests are ignored under Miri. Every other test still runs there.

### night-b19-fix-3 (TheJat-WSL, run 2)
- Evidence: `clang64-test`: "bin/chello2, made by clang and ld.lld on TheTaaJ, is not the build's chello". One byte apart: e_ident[EI_OSABI], 3 (GNU) in the build's, 0 in TheTaaJ's.
- Cause: libc's `ABI_NOTE` (shlib-2) was `#[used]`, which Rust 1.100 marks SHF_GNU_RETAIN (`.note.taaj.abi`, flags AR): that makes libc's object ELFOSABI_GNU. The host's ld.lld 21 carried it into the program, TheTaaJ's ld.lld 23 did not.
- Fix: the note is kept in the object by its exported name (`__taaj_abi_note`), not `#[used]`; user.ld's KEEP keeps it linked, as before.
- Proof: every member of libc.a is OSABI 0; chello linked by the host's ld.lld is OSABI 0, 126528 bytes as before, and its `.note.taaj` holds the TheTaaJ note. Boots: see the head's journal.


### night-b19-fix-12 (TheJat-WSL, reruns on 352cf0a57f)
- Evidence: `imaged64` and `aarch64-imaged`: "imaged refused /dchello: it was built soft float, and this system's shared libraries are hard float" (dclib, dyntls and dlopentest the same), then, with libc.so hard float, "refused /dyntls: its library libtls.so: it has no note of its float ABI"; "chello, chello-interp and dchello did not all say hello".
- Cause: tools/build-libc-so.sh (the shlib branches) built libc.so's Rust half for the soft-float targets - x86_64-unknown-none, and on AArch64 the kernel's KERNEL_A64_TARGET - while libc.a, the programs and imaged have been hard float since hardfloat-1 (main). libc.so's float note said soft, dynamic_start.o copies it into every program linked with libc.so, and imaged refused each one.
- Fix: libc.so's Rust half is built for libc.a's own targets - targets/x86_64-unknown-none-hardfloat.json, and the Makefile's USER_A64_TARGET (aarch64-unknown-none) - from source with RUSTC_BOOTSTRAP=1, as libc.a is.
- The same script's test libraries (libtls.so, liblate.so, ...) had no float note at all, and imaged refused dyntls: "its library libtls.so: it has no note of its float ABI". Each is now linked with dynamic_start.c built with TAAJ_LIBRARY - the note (the value libc.so's says) and __dso_handle, not the program's __taaj_program_array.

### night-b19-fix-13 (TheJat-WSL, reruns on 352cf0a57f)
- Evidence: `imaged64` and `aarch64-imaged`, once fix-12 let dlopentest's libraries load: "dlopentest: FAILED: RTLD_NEXT from liblate.so did not find liblatedep.so's dep_add".
- Cause: liblate.c's `late_next` is `return dlsym(RTLD_NEXT, name);`, and clang at -O2 made it a tail call on both CPUs (`jmpq *dlsym@GOT`, `br x2`). dlsym (libc/c/dlfcn.c) knows its caller by `__builtin_return_address(0)`, which was then the program's: RTLD_NEXT searched the objects after the program, and liblate.so, loaded local, has its scope apart.
- Fix: `late_next` is `__attribute__((disable_tail_calls))`, so dlsym is called from liblate.so. The disassembly has `callq` and `blr` now. RTLD_NEXT itself was right.

### night-b19-fix-15 (TheJat-WSL, reruns on 352cf0a57f)
- Evidence: `imaged64` and `aarch64-imaged` (checked by hand past maplate's failure): imaged never said spawn-5's "N of M pages the libraries' own" nor cache.rs's ", kept" / "from its kept image".
- Cause: both need each library's signed SHA-256, which imaged reads as the attribute `taaj:sha256` from /system. pkgfs-hash gave PackageStore that attribute, but the packages program serves the tree through `Live`, which passed on every Store method but `attributes`: the trait's default answered "none" for every file, so imaged checked nothing against a hash, kept no image and composed none from libc.so's pages.
- Fix: `Live` passes `attributes` on to the tree.

### night-b19-fix-14 (TheJat-WSL, reruns on 352cf0a57f)
- Evidence: `riscv64-disk-test`, run here for the first time with qemu-system-riscv64 10.2.1: "shell: missing: primes exited with code 0". primes ran and printed its primes, and the kernel said `[process] 64 "primes" exited with code 0`.
- Cause: the script (rv-disk-1) waited for and wanted the shell's "primes exited with code 0", but the shell says nothing of a program that exits 0 when it was not asked to (shell.rs `report`, since 2026-11). riscv64-pci-test waited for the same line, 60 s each run, and did not check it.
- Fix: both scripts wait for the kernel's line, `"primes" exited with code`, and riscv64-disk-test wants `"primes" exited with code 0`. TheKernel 864a6184d (on fce745dce0).

### night-b19-fix-16 (TheJat-WSL, reruns on 352cf0a57f)
- Evidence: `loongarch64-test`'s fault-nx boot hung (MaK's NX question); `timeout 120` sent QEMU its TERM, QEMU wrote "terminating on signal 15" and was still there, asleep, 4 minutes later. timeout waits for its command, so the test - and the run - would have waited forever; it ended only when its QEMU was killed by hand.
- Cause: loongarch64-test.sh and riscv64-test.sh run QEMU under `timeout 120` with no `-k`. They are the only boot scripts that run QEMU under timeout; the others start it in the background and stop it themselves.
- Fix: `timeout -k 10 120` in both: a QEMU still there 10 s after the TERM is killed. Shown with a command that ignores TERM (`sh -c 'trap "" TERM; exec sleep 60'`): under `timeout 2` it outlived the timeout and ended only when an outer 15 s KILL came; under `timeout -k 2 2`, killed at 4 s (exit 137).

### night-b19-fix-8 (TheJat-WSL, run 2)
- Evidence: `bigendian-net`: "unsupported operation: `open` not available when isolation is enabled", in `net/tests/http_client.rs`.
- Cause: the HTTP client's tests read their recorded answers (`tests/responses/*.http`) from the disk at their run; Miri, which runs them as s390x, cannot open a file. It was so on main too, where the part had not been run with Miri.
- Fix: the seven recorded answers are taken in with `include_bytes!` when the test is built. The tests are the same, and they run under Miri now.

### night-b19-fix-17 (TheJat-WSL, run 3's prebuild)
- Evidence: `bigendian-net` with fix-8, twice: the 141 unit tests and 4 of http_client's 11 passed, then Miri ran one test for an hour and more with nothing new (`limits`), at 100% CPU - stopped by hand; run 3 would have waited as long.
- Cause: `Reader::push` searched all of `pending` for the head's end ("\r\n\r\n" or "\n\n") at every push. `limits` gives a head of HEAD_MAX + 1 = 16385 bytes a byte at a time (both()), so about 16385²/2 comparisons for each pattern: under a second on the host, hours under Miri. A peer sending a byte at a time would cost TheTaaJ the same work.
- Fix: the Reader remembers how much of `pending` it has searched and found no end in, and starts the next search 3 bytes before that (an end cut between two pushes, of either kind, is still found); after a head is taken off, what follows is searched from its start. Two new tests: an end - CRLF CRLF, LF LF, CRLF LF, and after an interim 100 - cut between two pushes at every place, and a byte at a time; and HEAD_MAX bytes given a byte at a time still waiting, the next refused. With the search restarting 2 bytes before instead of 3, the first fails ("cut after 37 bytes").

### night-b19-fix-19 (TheJat-WSL, run 3)
- Evidence: `pages64-test` and `aarch64-pages-test`, both CPUs, the same each time: "1 of 118 checks failed", "a child from a sealed file has its code shared with it". The child held 1612 KiB (x86) / 1608 KiB (AArch64) at the start of main, and so did the parent.
- Cause: the check (J29) compared the child started by posix_spawn, which seals the program file, with the parent started by the shell, which did not. The shell seals now too, so the parent shares its code as well and the two hold the same: the premise was out of date, not the sharing.
- Fix: the child is measured against its own program headers (dl_iterate_phdr) instead of the parent. It must hold at least its writable pages (so they are counted when it starts and the comparison means something) and at least 16 pages under a copy of every loaded segment. Checked by hand with run 3's numbers and the new build's headers: x86 1600 KiB writable, 268 KiB code and constants, the child's 1612 + 64 <= 1868; AArch64 1600 and 272, 1608 + 64 <= 1872. A child with its code copied would hold 268 KiB more and fail. TheKernel night-b19-fix-19 (on 8d1afaaaec).

### night-b19-fix-21 (TheJat-WSL, run 3)
- Evidence: `aarch64-imaged-test` in run 3: "chello, chello-interp and dchello did not all say hello". sh said "dchello: not a program" (126), and only after it imaged said "linked /dchello with libc.so ahead of time: ... in 203599 us ... kept". The same link took 42593 us in the reruns.
- Cause: posix_spawn asks imaged to Prepare a program linked against libc.so and waited PATIENCE_TICKS for the answer: 20 ticks, 200 ms. With twelve boots at once the first link took 204 ms, so libc gave up and started the program as its file, which the kernel refuses (it needs libc.so): ENOEXEC, "not a program". dlopen waits 10 s (LOAD_PATIENCE_TICKS) for the same imaged.
- Fix: PATIENCE_TICKS is LOAD_PATIENCE_TICKS. Started as its file, a program that needs imaged can only fail, so waiting longer costs nothing it would have had; with no imaged nothing is asked or waited for, as before. A host test wants the two the same and at least 5 s; with the old 20 it fails.

---

## 771 · A server between two requests, lent nothing, that never ran again (lend-race-1)

[The entry](journal/771-lend-race-1.md)

```
make thread64-test aarch64-thread-test
```

The log has `threadcheck: N calls one after the other to a server at nice 19, every one answered`.

---

## 772 · The lossy network test took httpd's patience for a TCP fault (lossy-wait-1)

[The entry](journal/772-lossy-wait-1.md)

```
make lossy64-test aarch64-lossy-test
```

Says `host: 3 of 3 fetches whole, N asked again`.

---

## 773 · test-races-1: four tests that could fail by chance

[The entry](journal/773-test-races-1.md)

- `cargo test` in `fileserver` (171) and `ntfs`: all pass.
- `make secureboot64-test aarch64-secureboot-test hang64-test coverage`.

---

## 774 · make repeat names a failed part again, and what flakes on main (j95-flaky-1)

[The entry](journal/774-j95-flaky-1.md)

`make repeat PARTS="..." TIMES=N`. Only the shared builds the parts need can be given, so that LLVM is not built: `TEST64_SHARED="build-bootloader user64 mkiso iso64 cprogs64 tfstool-rs uefi-loader user-aarch64 cprogs-aarch64 kernel-aarch64 aarch64-esp"`.

---

## 775 · bigmem64-test's rare failures, run again on main (k50-bigmem-1)

[The entry](journal/775-k50-bigmem-1.md)

`make repeat PARTS="bigmem64-test aarch64-bigmem-test" TIMES=20`, with j95-flaky-1's `tools/repeat.py`.

---

## 776 · A test that could not run says so, and coverage shows it (coverage-skip-1)

[The entry](journal/776-coverage-skip-1.md)

- `tools/coverage.py ntfs ext4 fat` with the tools here: the same numbers as before (ntfs 92.4%, ext4 90.0%, fat 95.5%), no skip lines, and it passes.
- The same run in a private mount namespace with an empty `/usr/sbin` (`unshare -rm`, a tmpfs over it): ntfs 5.0% and ext4 14.6%, each with its skip lines under it, and `coverage: FAILED`. Before this change, that run would have shown only the two numbers below their floors.
- `make unsafe-check` fails only where `night-b19` itself does, in files this branch does not touch: `libc/src/threads.rs` (E0425, E0381), `user/src/bin/term.rs:1107` (a SAFETY comment; fixed in `night-b8`), and the RISC-V programs `kernel64` includes but that were not built in this tree.

---

## 777 · Routes and interfaces from a program (netinfo-1)

[The entry](journal/777-netinfo-1.md)

`make netinfo64-test` and `make aarch64-netinfo-test` need this host to have an IPv4 address off 10.0.2.0/24 (`hostname -I`'s first), and ICMP sockets allowed to the user running QEMU (`net.ipv4.ping_group_range`; here `0 2147483647`). Without them, the first ping is not answered and the test fails at its first step.

---

## 778 · Each thread its own signal mask, and _start's stack end found again (sigmask-thread-1)

[The entry](journal/778-sigmask-thread-1.md)

- `make boot64-test`: clib's `thread_masks` checks are in "library: N checks". `make wake64-test` for the writing-handler pattern.
- clib's exec check says which part failed: `M` the mask, `E` the environment, `S` the stack's end, `x` no exec.

---

## 779 · Non-blocking pipes (pipe-nonblock-1)

[The entry](journal/779-pipe-nonblock-1.md)

- `make boot64-test`: clib's pipe checks are in "library: N checks".

---

## 780 · sigwait, sigwaitinfo and sigtimedwait (sigwait-1)

[The entry](journal/780-sigwait-1.md)

boot64-test on this branch shows `cexec` failing, as on every branch from wake-lost-1. That is the base failure from j57-5 (MaK-WSL's), which cexec-path-1 fixes and which has been offered to MaK-WSL.

---

## 781 · A script's jobs, the rest of J84 (sh-jobs-2)

[The entry](journal/781-sh-jobs-2.md)

On night-b8, boot64-test's `cexec` check passes. On a base without cexec-path-1 it would fail (MaK-WSL's j57-5, fixed by cexec-path-1). boot64's `-c  bytes` line fails on night-b8 itself (see How I checked it).

---

## 782 · cargo: incremental builds, and rustc built here (cargo-2)

[The entry](journal/782-cargo-2.md)

- `make rustc64` first: about an hour, 15 GB in `host-tools/rustc-1.100.0`, and a host LLVM in `host-tools/llvm-23.1.5`. Then `make cargo64` and `make llvm64` (for lld).
- `make cargo64-test`: "after an edit, incremental compiled hello alone in N s (in full: M s)". If the edited build is ever not faster, look at the `== edited ==` and `== cold ==` parts of `build/cargo64.log.work/log`: a "Compiling itoa" in either, or an "ignoring cache", says what went wrong.

---

## 783 · rustc and cargo on AArch64 TheTaaJ (rustc-aarch64-1)

[The entry](journal/783-rustc-aarch64-1.md)

- `make rustc-aarch64` builds AArch64's rustc in `host-tools/rustc-1.100.0` beside x86_64's. Build rustc before cargo: `make rustc64 rustc-aarch64`, then `make cargo64 cargo-aarch64`. `tools/build-rustc.sh std ARCH` brings back one target's std (`build/taaj-sysroot`) on its own. If the tree is new (a changed patch or script remakes it), the host's LLVM and stage 1 come first, about an hour. After that it takes about half an hour more. The tree with both CPUs is about 20 GB.
- `make aarch64-cargo-test` needs `make rustc-aarch64` and `make llvm-aarch64` (for lld). It runs for about ten minutes under TCG.
- `CARGO_A64_SPEED=say` only says the incremental build's time, if a slower machine ever makes the check flaky.

---

## 784 · rustc's fixed cost per run on TheTaaJ (rustc-startup-1)

[The entry](journal/784-rustc-startup-1.md)

- `make rustc64-test` now says "an empty crate in N s" and fails only past `EMPTY_MAX` (10 s; 120 s for `aarch64-rustc-test`).
- A libc change reaches rustc only when it is linked again. `make rustc64` does that, and the stage 2 compiler then holds `__taaj_file_read_into` (`nm`). build-llvm.py relinks lld when libc.a is newer.

---

## 785 · The whole of CMake on TheTaaJ: cmake, ctest and cpack (cmake-2)

[The entry](journal/785-cmake-2.md)

- `make cmake64` (or `cmake-aarch64`) the first time unpacks the release (157 MB), builds the host's bootstrap cmake (309 files), configures CMake for TheTaaJ (about 30 s) and builds it: about 150 MB under `build/cmake/ARCH/build`.
- If the configuration fails, look at `build/cmake/ARCH/build/configure.log`. The bootstrap's cmake keeps no log of failed checks, so redo the failing check by hand with the toolchain file's flags, as I did for `pthread_atfork`.
- `make cmake64-test` boots once, with about 12 steps typed. Each step's output is between its `== NAME ==` lines in `build/cmake64.log.work/log`.

---

## 786 · C++ projects under CMake on TheTaaJ, with its own clang++ (cmake-3)

[The entry](journal/786-cmake-3.md)

- `make cmake-cxx64-test` needs TheTaaJ's LLVM (`make llvm64`): about 25 minutes with `LLVM_JOBS=4` and 1.1 GB, and a host LLVM in `host-tools/llvm-23.1.5`. That is copied in, or built by `make host-llvm` in an hour or two. Don't run the LLVM build without `LLVM_JOBS`: it starts one compile per CPU.
- The disk is 384 MiB: clang alone is 85 MB, and libc++'s headers are about 1,000 files.
- If it hangs in ctest, look at the last lines of `build/cmake-cxx64.log.work/log`: a `[process] ... exited` with nothing after it is the kernel's lost wake-up (Bugs), not CMake.

---

## 787 · night-c1: the branches behind the batches, combined and tested once

[The entry](journal/787-night-c1.md)

- `make test64` (the whole of it). For the bugs above: `make boot64-test imaged64-test`.
- init's stops of services in passing boots were looked into too (seven boots' logs, TheJat-WSL): each comes right after the test's own order to stall, so init's limits are not too strict.

## night-c1-fix-1 (TheJat-WSL, run c1)

- Evidence: `aarch64-netinfo-test` in run c1: "the defaults shown were not the lease's, the admin's, the lease's: dhcp 10.0.2.2|route default none|admin 10.0.2.3|dhcp 10.0.2.2|". The table had shown the three defaults it should, and the service had said each change; init stopped nothing.
- Cause: the kernel wrote "[net] IPv6: ... on the wire" just after the prompt ("taaj:/bin> [net] IPv6: ..."), so the echo of the next typed line, "route default none", landed alone on its line. netinfo-test.sh read the defaults with `^route +default ` and the table's order with `^route +`, and a typed route command matches both.
- Fix: both read only table lines, which always say how their network is reached: `^route +[^ ]+ +(by way of|straight on) `. The script's other matches either want a whole table line (`... on 0, admin$`) or a program's answer (`route: `, `ping: `), which no typed command gives. Checked over run c1's failed aarch64 log (new: dhcp 10.0.2.2|admin 10.0.2.3|dhcp 10.0.2.2|, the echo left out) and its passing x86_64 one (the same, the table's eight lines either way). TheKernel night-c1-fix-1 (on b8157afe8c).

## night-c1-fix-3 (TheJat-WSL, run c1)

- Evidence: `libmake64-test` in run c1: "make install did not exit with code 0"; on TheTaaJ, "cp: /bin/sh.new: the file system is full", after libc.a (3434572 bytes) and eleven programs (2004610 to 2186398 bytes each) were installed. The disk (libc-make-test.sh, 16384 blocks) had 13000 free at the start. init stopped nothing.
- Cause: libc grew, as expected. The x86_64 libc.a was 355 members, 2895922 bytes, in run 4 (night-b8-b19); it is 361 members, 3431008 bytes, at night-c1 (AArch64: 352 → 356 members, 3084216 → 3390836 bytes). The six new members are ML-KEM and ML-DSA (`mlkem-native*`, `mldsa-native*`, 405552 bytes together), and libc's one Rust object, now 1188344 bytes, calls them (`taaj_mldsa_verify` and the others are undefined in it). A program linked by clang and lld loses what it does not use (`--gc-sections`): chello is 158784 bytes and has none of them. tcc has no such step: a program that needs anything from the Rust object takes all of it, and with it the post-quantum code, so each program tcc builds on TheTaaJ is about 2 MiB. Twelve of them, built and then installed, no longer fit beside the two libraries. No regression: the growth is the crypto chain's, and only tcc's links carry it.
- Fix: the test's disk is 32768 blocks, 128 MiB, for both CPUs' libmake boots (the same script). TheKernel night-c1-fix-3 (on night-c1-fix-1).

## night-c1-fix-2 (MaK-WSL, run c1)

- Evidence: `intremap64-test` in run c1: `cat long` printed its 300 lines and "[process] 389 cat exited with code 0" was logged, but "[shell] ran" never came: the last line typed "did not run". The state dump had the shell blocked, every CPU idle and process 388 "forever" asleep, though its line had been stopped with Ctrl+C long before.
- It looked like a lost wake-up of the kernel's and was not. The shell was waiting for 388, the command before. From `service restart init` on, each "[shell] ran X" came before "[init] started X", and each Ctrl+C ended the process of the line before (386, then 387). The line before all that was `with programs askoff`, which had said "no answer from init".
- Cause: the shell's answers from init came back on the request channel, whose end every program given "init" shares. askoff (K28's test) reads there too. It gave up before its answer came: most likely it met the shell's own "ok" first - with a handle, for which it had no room, so its receive failed at once (BufferTooSmall; that askoff did not say which error, and the only other way is 5 s without init). init's answer to it came after, with nobody left to read it, and the shell took it for the answer to its next command. From there it was one answer behind, and waited for the process of the line before: unnoticed while that one had ended, for ever when it slept. A program given "init" could also have taken an answer, and the process handle in it, that was the shell's.
- Fix: the shell brings a channel of its own for each answer (`abi::init::REPLY`), as every other asker already did. An init that ends with the request in hand is then an error the shell says, not a wait for ever. init's log knew the shell by its having no REPLY; it is now told (`abi::init::SHELL`, a bit of the request's flags that is not a startup flag), so "started X for the shell" stays as the tests read it. askoff says which error it met.
- Checked from now on: askoff asks twice and reads one answer, so one is left on the shared channel in every boot that runs it, not one in many. The commands typed after it (`service restart init`, the `forever`s, `cat long`) then fail with a shell that reads there.

## night-c1-fix-4 (TheJat-WSL, run c1)

- Evidence: `aarch64-conformance-test` and `conformance64-test` in run c1, on the host before either booted: "put: no free blocks", "cannot put math_yn" / "cannot put math_sqrtf".
- Cause: 314 conformance programs build now (night-c1's pthread_atfork lets `regression_pthread_atfork-errno-clobber` build; run 4 built 313). Their files take 16144 blocks on AArch64 and 17224 on x86_64; a 64 MiB volume has 16379 free when it is made. In run 4 the disks started 10.8% (AArch64) and 4.4% (x86_64) free. The programs carry no post-quantum code (clang's `--gc-sections`); the growth is the test's own.
- Fix: conformance-test.sh's disk is 32768 blocks, 128 MiB (both CPUs). Checked on the host: every program of each CPU's list put on a new disk, with 16110 (AArch64) and 15023 (x86_64) blocks left. TheKernel night-c1-fix-4.
- The other disks the tests make, from how full TaajFS found each when it mounted it (run c1's logs; run 4's for the parts c1 had not reached):
  - Under 15% free, and grown here: rustc64-test's, 11996 of 81920 blocks free (14.6%) in run 4; both rustc boots' disks are 98304 blocks, 384 MiB (Makefile). aarch64-rustc-test had not run here before.
  - Under 15% free on purpose, not changed: fsbench (fills the volume: 92 and 108 of 8192 left), logspace (fills it to 1.2 MiB on the host: 288 of 8192), times (a 300 MiB file on 320 MiB: 4826 of 81920).
  - Under 15% free, not changed here: install64-test's installed TaajFS, 1038 of 7931 (13.1%). Its size is the installer's layout of the 64 MiB target (32 MiB EFI partition, 30 MiB TaajFS), which the test checks word for word; growing it changes what the installer is expected to say, a change of its own.
  - Every other disk had more than 15% free (ab64's 16.0-16.7% the least, clang64's 18.6% next).

## night-c1-fix-5 (TheJat-WSL, run c1)

- Evidence: the coverage part of run c1: "keyring 99.7% lines, 100.0% funcs, 315 lines, floor 100, BELOW ITS FLOOR". Measured alone (`tools/coverage.py keyring`), the one line no test ran is `keyring/src/lib.rs:584`, `return Err(Error::Length)` in `import_kept`.
- Cause: the check that an imported secret is as long as its kind's (a sign-hybrid key's 64 bytes, the others' 32), added when taajfs-chain-c1 was merged into night-c1 (taajfs-chain-c1-on-c1). No test asked for it.
- Fix: the import test (`imports`, run with both suites) imports 32 bytes as a sign-hybrid key and 64 as a seal key: both LENGTH, no key kept by either name, the ring's names unchanged. keyring at 100% of its 315 lines again; the floor is as it was. TheKernel unchanged (night-c1-fix-4's, cf3d49f).

## night-c1-fix-6 (TheJat-WSL, run c1)

- Evidence: `pages64-test` and `aarch64-pages-test` in run c1: "held at the start of main: 1616 KiB ... by posix_spawn; the program's segments: 1620 KiB writable, 276 KiB code and constants" (AArch64: 280), then "a child from a sealed file has its code shared with it" failed. init stopped nothing.
- Cause: night-b19-fix-19's check wanted the child to hold at least its writable pages, so that the comparison would mean something. pages grew with night-c1 (its RW segment, 405 pages), and the child held 4 KiB less than that: not every last page of zeroed data is counted when a program starts. The sharing itself held: 1616 + 64 KiB against 1896 (x86_64) and 1900 (AArch64) for a copy of every segment.
- Fix: the child must hold no less than its writable pages less 16, and no more than every segment less 16 pages; a failure says which bound broke and by how much. Checked with the numbers of run c1 (1616 against 1620 writable: 60 KiB to spare; 216 and 220 KiB under a copy) and of night-b19's run 3 and its retries (1608 and 1612 against 1600: 72 to 76 KiB to spare). A child with its code copied holds about 276 KiB more and still fails; one whose data were not counted at the start would hold a few hundred KiB and fail the other side. TheKernel night-c1-fix-6 (on night-c1-fix-4).

## night-c1-fix-8 (TheJat-WSL, run c1)

- Evidence: `power64-test` in run c1: "build/power64.log.q35-off: fs did not go on without the disk driver that gave up". The boot had done it: "[init] ahci ended (code 5) 5 times in 30 s - giving up on it", then, seven lines on, "[fs] no disk (no disk (or its driver stopped)): files in memory only". init stopped nothing.
- Cause: power-test.sh wanted fs's line within three lines of the giving-up (`grep -A3`). Between them came three of the registry's "may ask for" lines, mnt's (which, with the TaajFS chain, names encrypted volumes too) and imaged's: the order services start in, not a fault. In the q35-reboot boot fs's line came next, and it passed.
- Fix: after each "ahci ... giving up on it", the first "[fs] " line must be "no disk ... files in memory only", however far on; nothing before the giving-up counts, and there must be at least one. It was the script's only fixed window. Checked: run c1's q35-off (old window fails, new passes) and q35-reboot (both pass, two give-ups); the logs of an earlier run on main, 2026-11-26 (both pass); and three made-up logs - without fs's line, with another fs line first, and without the giving-up - which the new check fails. TheKernel night-c1-fix-8 (on night-c1-fix-6).

## night-c1-fix-7 (TheJat-WSL, run c1)

- Evidence: `crypto-ct-test` in run c1: "a function has a branch nobody has read". More branches than branches.txt holds in six functions: x86_64 mlkem-native `indcpa_dec` 16 (15 read) and `indcpa_enc` 20 (16), mlkem-native-avx2 `dec` 3 (2) and `shake256` 9 (8), AArch64 mldsa-native `pack_sig_h` 8 (7) and `signature_internal` 27 (26); about 25 others had fewer. It passed on crypto-chain-c1's tree, and on a fresh tree of night-c1-fix-5.
- Cause: the compiler, not night-c1's code. branches.py runs `clang` from PATH, and the Makefile puts host-tools' LLVM 23 first on PATH where host-tools is built - in the run tree, not in a fresh one, which has the system's clang 21.1.8. Nothing branches.py compiles changed between crypto-chain-c1 and night-c1: crypto/ and ports/ are the same; of the libc headers it reads, stdlib.h gained a `ptsname` declaration and sys/types.h an `id_t`, neither used. The fresh night-c1-fix-5 tree with LLVM 23 put first on PATH gives the run's six counts exactly; with clang 21 it passes.
- The new branches, read in LLVM 23's assembly against clang 21's:
  - `indcpa_enc`: four loops by a counter to a constant: `cmpq $128/$256/$384, %rdx` (the public key's 12-bit coefficients unpacked, 4 at a time, each polynomial its own loop) and `cmpq $128, %rax` (v compressed to 4 bits, 4 bytes at a time). The other 16 are clang 21's, the same in form.
  - `indcpa_dec`: clang 21's two nested counters (64, then 3) and its 128 became six counters: 128 (the ciphertext's v), 128, 256 and 384 (s's 12-bit coefficients, loop indexes only), 256 and 256. All `cmpq $N` on an index incremented by 4 or 8. The middle eight are clang 21's.
  - mlkem-native-avx2 `dec`: `cmpq $1112, %rax`, the index of the constant-time ciphertext comparison (1088 bytes from offset 24, XORed and ORed together 32 bytes a pass): clang 21 unrolled it whole.
  - mlkem-native-avx2 `shake256`: `cmpq $64, %rcx` with rcx = the squeezed length (at most 136) and 192: whether a second 64-byte copy is needed. The output length is public.
  - `pack_sig_h` (AArch64): a 16-byte vector loop (`cmp x14, #128`) beside clang 21's byte loop, chosen by a pointer-overlap check (`tbz` on `cset lo` of the two buffers' ranges): counters and addresses. The hint branches are clang 21's (and public by mldsa-native's design, entry mldsa-2).
  - `signature_internal` (AArch64): the same vector loop inlined there (`cmp x12, #128`).
  - None depends on secret data: each is a loop counter against a constant, a public length, or the vectoriser's overlap check.
- Fix: those six counts raised in branches.txt to LLVM 23's; the 25 that are lower under LLVM 23 keep clang 21's. Each count is now the larger of the two compilers', so crypto-ct-test passes with either (both run here). branches.py says so, and that `--update` with one clang must keep the other's larger counts. TheKernel unchanged (night-c1-fix-8's, 22641d2).

## night-c1-fix-9 (MaK-WSL, run c2)

- Evidence: `speech64-test` in run c2 (night-c1 96a6656834), its first failure: "the recording does not hold the voice". The voice was there: 6040 ms recorded, 4000 ms voiced, median pitch 116 Hz, and the card had 0 underruns.
- Cause: the test added up what `say` and the screen reader said *whole* (1531 + 2120 + 1122 = 4773 ms) and allowed the recording a quarter more or less. The reader had also begun an utterance that newer text cut off ("[speaker] cut off by newer text"), as it should. It was heard for about 1.3 s, and recorded, and nobody says how long it was. When the keys come a little later, more of it is heard: here 27% over.
- Fix: the recording is compared with what the card played, which the audio driver counts ("[audio] played N bytes", at the rate its "playing" line says), within a fifth; and the card must have played all that was said whole. Over the recordings kept here: the failed run 6040 of 6234 ms played (-3%); two older passing runs 4320 of 4773 (-9%), where played and said whole are the same to the millisecond. A tenth, the limit first tried, would have been too near those. A recording cut to 2520 ms, and a log with no "played" line, still fail.

---

## 788 · TLS key shares on P-256, and the HelloRetryRequest (tls-4)

[The entry](journal/788-tls-4.md)

- `cargo test --release --features audited` in tls/ runs the unit tests and the OpenSSL ones (passed over where there is no `openssl`); `--features c,audited` in crypto/.
- `make tls64-test` and `make aarch64-tls-test`: s_client's view of the machine's server is `build/tls64.log.sclient` (and aarch64's); it should say "Peer Temp Key: ECDH, prime256v1".
- Run on TheJat-WSL, 2026-12-11, one at a time under `/tmp/taaj-test64.lock`:
  - tls64-test and aarch64-tls-test passed. On both CPUs s_client said "Verify return code: 0 (ok)" and "Peer Temp Key: ECDH, prime256v1, 256 bits" and got the page, and tlsget's three connections were checked, the ECDSA one after a HelloRetryRequest for P-256;
  - crypto-ct-test passed; boot64-test passed; aarch64-test "all passed";
  - no openssl was left after them.

---

## 789 · ML-KEM-768, and TLS's X25519MLKEM768 (mlkem-1)

[The entry](journal/789-mlkem-1.md)

- `cargo test --release --features c,audited` in crypto/, `--features audited` in tls/ (the OpenSSL tests are passed over where there is no `openssl`; 3.5 or later is needed for X25519MLKEM768).
- `python3 crypto/tools/vectors.py --mlkem DIR` remakes the ML-KEM and SHA-3 vectors from the six files its doc names.
- `make tls64-test` and `make aarch64-tls-test`: s_client's view of tlsserve over the hybrid is `build/tls64.log.sclient-X25519MLKEM768` (and aarch64's); it should say "Negotiated TLS1.3 group: X25519MLKEM768".
- Run on TheJat-WSL, 2026-12-11 and 12, one at a time under `/tmp/taaj-test64.lock`:
  - tls64-test and aarch64-tls-test passed. On both CPUs s_client said "Negotiated TLS1.3 group: X25519MLKEM768" to the machine's tlsserve, and "Peer Temp Key: ECDH, prime256v1" for the P-256 one. tlsserve served its two connections. tlsget's three connections were checked, the RSA one over X25519MLKEM768 alone;
  - boot64-test passed; aarch64-test "all passed";
  - no openssl was left after them.
- `make crypto-ct-test` passed; `make crypto-timing CT_SECONDS=10` as above.

---

## 790 · mlkem-native as the audited suite's ML-KEM-768 (mlkem-2)

[The entry](journal/790-mlkem-2.md)

`make crypto-ct-test` now also builds mlkem-native to assembly for both CPUs (in crypto/target/branches/mlkem-native) and takes a few seconds longer. A new branch in a vendored function fails like one in ours. Read it in the `.s` file and record it with `--update`. To check the vendored copy against its sums: `cd ports/mlkem-native && sha256sum -c SHA256SUMS`.

---

## 791 · ML-DSA-65, post-quantum signatures (mldsa-1)

[The entry](journal/791-mldsa-1.md)

`cargo test --release --features c,audited` in crypto runs everything, about 2 s more than before. `tools/vectors.py --mldsa DIR` remakes the vector files from the five JSON files named in its doc comment. To time signing's secret part, use `make crypto-timing` and its "ML-DSA-65 sign, one attempt" row: whole signatures vary with the number of attempts by design.

---

## 792 · mldsa-native as the audited suite's ML-DSA-65 (mldsa-2)

[The entry](journal/792-mldsa-2.md)

`make crypto-ct-test` now builds mldsa-native to assembly for both CPUs too (crypto/target/branches/mldsa-native). A new branch in a vendored function fails like one in ours: read it in the `.s` file, then `--update`. To check the vendored copy: `cd ports/mldsa-native && sha256sum -c SHA256SUMS`. The stack test is now 256 KiB deep; a function that needs more must raise `DEPTH` in wiping.rs.

---

## 793 · Hybrid package signatures: Ed25519 and ML-DSA-65 (pkgsig-pq-1)

[The entry](journal/793-pkgsig-pq-1.md)

`cargo test` in pkg runs the signature and package tests (add `--features audited` to compare the suites). `make packages64-test` boots both CPUs with a hybrid test key and checks the downgrade, a classic package under the default, and the same refused after `echo hybrid > /packages/policy`. To try by hand: `pkgtool key k` (hybrid) or `pkgtool key k --classic`, `pkgtool pack p.pkg --key k.seed ...`, `pkgtool show p.pkg --trust k.pub --policy hybrid`. A tree's `build/signing.*` from before this branch is Ed25519 alone; remove both files to get a hybrid one.

---

## 794 · Hybrid signing keys in the keyring (keyring-pq-1)

[The entry](journal/794-keyring-pq-1.md)

`cargo test --release --features audited` in keyring runs the hybrid tests in both suites. `make keyring64-test` / `make aarch64-keyring-test` boot twice, now on 4096-block disks; the second boot signs a package with a kept hybrid key and `pkg add`s it. To try at the shell: `keyring unlock < pass`, `keyring make sign-hybrid k`, `keyring public k raw > /packages/trusted/k.pub`, `keyring sign k TheTaaJ package 1 < UNSIGNED > SIGNED`, then `pkg add SIGNED`. An unsigned package is any package with its block cut off (`head -c -102` for an Ed25519-signed one, `-3411` for a hybrid one).

---

## 795 · The AVX2 builds of mlkem-native and mldsa-native (pq-avx2-1)

[The entry](journal/795-pq-avx2-1.md)

`cd crypto && cargo test --release --features c,audited` runs each build by name on an AVX2 host, and prints "no AVX2 here, its build not run" on a host without it. `make crypto-ct-test` counts the AVX2 build's branches. `make crypto-timing` times both builds. `cargo run --release --features audited --example pq_speed` compares their speed. `TAAJ_CPU=host make tls64-test` (KVM, a host with AVX2) checks that tlsserve used AVX2; plain `make tls64-test` checks it used the portable C.

---

## 796 · The CPU's own crypto instructions (aes-ni-1)

[The entry](journal/796-aes-ni-1.md)

- `cd crypto && cargo test --release --features c,audited` runs the hardware path and tests/hardware.rs. `TAAJ_CRYPTO_HW=portable cargo test --release --features c,audited --test vectors --test differential` runs the portable one; `make kernel64-test` runs both.
- `cargo run --release --example hw_speed` measures throughput.
- `make crypto-timing` has rows for ours on the hardware and on the portable code.
- On TheTaaJ, ccrypto's first line says what ours ran on. QEMU's own CPU: portable. `TAAJ_CPU=host` under KVM: the host's instructions.

---

## 797 · SSH, the client's first step (ssh-1)

[The entry](journal/797-ssh-1.md)

- `cd ssh && cargo test --release --features audited` is the crate. `SSH_FUZZ_ROUNDS=N` runs the stream test longer. `SSHD=/path/to/sshd` runs tests/openssh.rs against that sshd; without it, /usr/sbin/sshd or nothing.
- `make kernel64-test` runs the crate's tests; `make coverage` includes it.
- `make ssh64-test` and `make aarch64-ssh-test` need sshd on the host (`sudo apt install openssh-server`; `sudo systemctl disable --now ssh` if no listening server is wanted, as the tests start their own on high ports, as you, with no root). Without it they say "no sshd here" and pass: so a pass means something only where `/usr/sbin/sshd` exists. On TheJat-WSL it does now.
- The boot tests type `~` (10 s) or `~~` (90 s) to wait; there is no `~~~`.
- `tools/fuzz.sh run 60 ssh` is the fuzz target.
- `python3 -I ssh/tests/make-vectors.py > ssh/tests/vectors.txt` remakes the known answers (Python's `cryptography`).

---

## 798 · A signed repository: pkg update and pkg fetch (repo-1)

[The entry](journal/798-repo-1.md)

- `cd pkg && cargo test --features audited` and `cd tools/pkgtool && cargo test --release` are the host tests. `python3 -I tools/coverage.py pkg` checks the floor.
- `make repo64-test` boots both CPUs under the lock. It needs `openssl` on the host, and uses its own free port, never a fixed one. Logs: `build/repo64.log.x86_64`, `.aarch64`, `.server`; the repositories it made are in `build/repo64.log.work`.

---

## 799 · System updates: a set switched whole, kept, rolled back (update-1)

[The entry](journal/799-update-1.md)

- `cd pkg && cargo test --features audited switch` runs the switching tests, the cut ones among them.
- `make update64-test` boots each CPU three times on one disk: update, reboot, rollback, reboot, update again and confirm. Logs: `build/update64.log.x86_64.1` … `.aarch64.3`.
- `make repo64-test` (repo-1) now expects hello 1.0.0 still on the disk at its end: it is in the set its first update kept.

---

## 800 · The crypto chain in one branch (crypto-chain-c1)

[The entry](journal/800-crypto-chain-c1.md)

- The whole chain: `make crypto-ct-test`; `cargo test --release --features c,audited` in `crypto`, `--features audited` in `tls`, `ssh`, `pkg` and `keyring`.
- The boots: `make tls64-test aarch64-tls-test ssh64-test aarch64-ssh-test keyring64-test aarch64-keyring-test packages64-test repo64-test update64-test`.

---

## 801 · The block cache in one arena, and the deferred create on by default (block-arena-1)

[The entry](journal/801-block-arena-1.md)

- `make smallfiles64-test` (with `QUICK=1` for 1000 files on the PC alone): fs-defer is on now; `NODEFER=1` measures the old way.
- `cd taajfs && cargo test cache`: the arena's tests among the cache's.

---

## 802 · Encrypted TaajFS volumes, the first slice (tfs-crypt-2, K184)

[The entry](journal/802-tfs-crypt-2.md)

- **`cd taajfs && cargo test`:** the sealed tests take about 15 seconds with crypto built optimised (set in taajfs's Cargo.toml for the dev and test profiles). Unoptimised they took minutes.
- **tfstool now needs a C compiler**, because the audited library is built from C (clang, or $CC, and llvm-ar or ar), as the user programs already need.
- **`make tfscrypt64-test`** (and `aarch64-tfscrypt-test`): a key file of 32 random bytes, an encrypted volume of 32 MiB made by tfstool, a blank third disk of 16 MiB. Both are in test64's parts.
- **An encrypted image from the host:** `head -c 32 /dev/urandom > key; tfstool --key-file key mkfs vol.img 8192 --encrypt`.

---

## 803 · Encrypted TaajFS: seal-tree copies, /mnt, rotation (tfs-crypt-3, K184)

[The entry](journal/803-tfs-crypt-3.md)

- **`make tfscrypt64-test`** and `aarch64-tfscrypt-test` now boot twice: tfscrypt, then mnt. The second boot puts `/etc/mnt/key` and `/etc/mnt/options` on the system disk with tfstool, and gives the volume's drive `discard=unmap` so that `fstrim /mnt` has a disk that takes discards.
- **To mount an encrypted volume at /mnt by hand:** `tfstool --key-file key mkfs vol.img 8192 --encrypt`, put the key on the system disk as `etc/mnt/key`, and give vol.img to QEMU as a second disk.

---

## 804 · Encrypted TaajFS: the key ring's key, no key file (tfs-crypt-4, K184)

[The entry](journal/804-tfs-crypt-4.md)

- **`make tfscrypt64-test` and `aarch64-tfscrypt-test`** now boot four times. The last two run on two CPUs and take a few minutes more (the ring's Argon2id under TCG).
- **To use an encrypted volume with the key ring by hand:** `head -c 32 /dev/urandom > key`, `tfstool --key-file key mkfs vol.img 8192 --encrypt=keyd:disk`, put key on the system disk, then on TheTaaJ `keyring unlock < pass`, `keyring import seal disk /key`, `rm /key`. From then on /mnt appears once the ring is unlocked.

---

## 805 · Writable clones, and a roll back that keeps what it undoes (snap-2, J114)

[The entry](journal/805-snap-2.md)

- `cd taajfs && cargo test clone roll_back free_space scrub_reads`: the new tests; `cargo test --test sealed snapshots_clones`: the encrypted one.
- `make snapshot64-test` / `make aarch64-snapshot-test`: one boot each, two CPUs, a few minutes.
- By hand: `tfstool snapshot v.img take s`, a change, `tfstool snapshot v.img clone s c`, `tfstool snapshot v.img in c put f file`, `tfstool snapshot v.img rollback s`, `tfstool snapshot v.img list` shows `rolled-back-...`.

---

## 806 · Snapshots, clones and roll backs through the file service; the `snap` command (snap-3, J114)

[The entry](journal/806-snap-3.md)

- `cd fileserver && cargo test snapshots_clones_and`: the protocol test.
- `make snapshot64-test` / `make aarch64-snapshot-test`: two boots each now, both on two CPUs.
- By hand at TheTaaJ's shell: `snap take s`, a change, `snap rollback s`, `snap list` (shows `rolled-back-...`), `snap --reader list` (refused).

---

## 807 · The TaajFS chain on night-b19: block-arena-1, tfs-crypt-2/3/4, snap-2, snap-3 (taajfs-chain-b19)

[The entry](journal/807-taajfs-chain-b19.md)

- `cargo test` in `taajfs` and `fileserver`.
- The boots: `make tfscrypt64-test aarch64-tfscrypt-test snapshot64-test aarch64-snapshot-test scrub64-test fstools64-test smallfiles64-test discard64-test`.

---

## 808 · Writing ext4 through its journal (ext4-3)

[The entry](journal/808-ext4-3.md)

- **`cd ext4 && cargo test`:** needs mkfs.ext4, e2fsck and debugfs (e2fsprogs 1.47 was used); without them each test says so and passes. The cut tests copy a 32 MiB image for every cut and run e2fsck twice on each; about 2 minutes in all.
- **`make mnt64-test`** (and `aarch64-mnt-test`): the ext4 step now writes; the host checks with e2fsck -fn and debugfs.

---

## 809 · Big directories, links, attributes and open files on ext4 (ext4-4)

[The entry](journal/809-ext4-4.md)

- **`cd ext4 && cargo test`:** needs mkfs.ext4, e2fsck and debugfs (e2fsprogs 1.47.2 here). The level tests make tens of thousands of names; the cut tests copy an image for every cut. About 4 minutes in all.
- **`make mnt64-test`** (and `aarch64-mnt-test`): the ext4 step also makes a symbolic link and a hard link.

---

## 810 · The orphan file and extended attributes on ext4 (ext4-5)

[The entry](journal/810-ext4-5.md)

- **`cd ext4 && cargo test`:** needs mkfs.ext4, e2fsck and debugfs (e2fsprogs 1.47.2 here; `orphan_file_size=1k` needs 1.47). getfattr is not needed: debugfs's `ea_list` and `ea_get` read the attributes with no root and no loop mount. About 4 minutes; the cut test is 2 of them.
- **`make mnt64-test`** (and `aarch64-mnt-test`): the ext4 step also sets an attribute with `attr` and reads it back.

---

## 811 · The TaajFS chain and ext4-3/4/5 on main (taajfs-chain-c1)

[The entry](journal/811-taajfs-chain-c1.md)

- `cargo test` in `taajfs`, `fileserver`, `ext4` and `keyring`.
- The boots of taajfs-chain-b19's note, and `make mnt64-test aarch64-mnt-test trimdisk64-test keyring64-test aarch64-keyring-test boot64-test`.

---

## 812 · Shrinking a TaajFS volume over blocks in use, offline and online (shrink-1, J118)

[The entry](journal/812-shrink-1.md)

- `cd taajfs && cargo test shrink`: the new volume tests (and names255-1's); `cargo test copies` for the copies.
- `make shrink64-test` / `make aarch64-shrink-test`: one boot each, two CPUs, a few minutes.
- By hand: `tfstool grow v.img N`, fill it, put a file, delete the filler, `tfstool shrink v.img OLD`, `tfstool fsck v.img`. On TheTaaJ: `shrinkfs / BLOCKS`, then `df`.

---

## 813 · Shrinking an encrypted TaajFS volume: its seal tree moved inside the old end (shrink-2, J118)

[The entry](journal/813-shrink-2.md)

- `cd taajfs && cargo test --test sealed shrink`: the three encrypted shrink tests (the cut test, about 80 cuts, takes under a second in release).
- `make shrink64-test` / `make aarch64-shrink-test`: two boots each on two CPUs, the second the encrypted shrink with keyd. A few minutes.
- By hand: `tfstool --key-file K mkfs v.img 8192 --encrypt`, fill it, `tfstool --key-file K shrink v.img 4096`, `tfstool --key-file K fsck v.img`.

---

## 814 · taajfs's tests: faster under coverage, and the error paths tested (taajfs-tests-1)

[The entry](journal/814-taajfs-tests-1.md)

- `cargo test` in taajfs runs everything whole. `TAAJ_COVERAGE=1 cargo test` runs it as coverage does.
- `python3 tools/coverage.py taajfs`: about two minutes.

---

## 815 · night-c2: the three shrink branches on main, and what the merge left out

[The entry](journal/815-night-c2.md)

- `cd fileserver && cargo test mounts`
- `make shrink64-test`, `make aarch64-shrink-test`: two boots each, the second with an encrypted volume at /mnt.

---

## 816 · Memory low said at once, and a sound test that knows an underrun (k50-pressure-1)

[The entry](journal/816-k50-pressure-1.md)

- `make boot64-test aarch64-test` (the self-test), `bigmem64-test aarch64-bigmem-test swap64-test`, `audio64-test`.
- `make repeat PARTS="bigmem64-test audio64-test" TIMES=20`.

---

## 817 · Six more tests that a busy host could fail (j95-flaky-2)

[The entry](journal/817-j95-flaky-2.md)

- `make audio64-test aarch64-keys-test aarch64-test intremap64-test boot64-test hibernate64-test`.
- Then J95's rounds go on with these in.

---

## 818 · The clock goes before the serial port (serial-tick-1)

[The entry](journal/818-serial-tick-1.md)

- `make logspace64-test`. The watchdog's `KERNEL HUNG` or a long `CPU 0 had no tick for` in a flood of output is this.

---

## 819 · The serial port gets half a tick, not all of it (serial-share-1)

[The entry](journal/819-serial-share-1.md)

- No test of its own in `make test64`. By hand: `logcheck flood 65536` typed on a machine with two CPUs; `[init] ... has not answered` must not come.
- `hibernate64-test`: a first line of the resumed kernel's that begins inside another line is bug 2.
- `clib was stopped` in a boot's log is bug 3: the keys ran ahead.

---

## 820 · `mem` counts the machine's memory, not its addresses (mem-count-1)

[The entry](journal/820-mem-count-1.md)

- No check of its own in `make test64`. By hand: `mem` on `make run-aarch64-screen` says 512 MiB in all.

---

## 821 · The system is on the disk it was started from (boot-stick-1: K1, K12)

[The entry](journal/821-boot-stick-1.md)

- Automated: `make stickinstall64-test` (in `make test64`), four machines; `cd usb && cargo test`.
- `[init] not started from an internal disk: the system's disk is the USB stick, ...` is right on a machine started from a stick, and wrong on any other.
- By hand: `docs/milestones/real-pc-list.md`, steps 2 and 3.

---

## 822 · Two USB controllers, and more than 8 devices on each (usb-two-1: K76)

[The entry](journal/822-usb-two-1.md)

- Automated: `make usbtwo64-test` (in `make test64`), three machines at once: `both` (twelve devices on the second controller, hubs in a row, a serial and a network adapter, each driver restarted), `silent` (the second driver stopped), `system` (started from a stick on the second). Host: `cd usb && cargo test` (`two_controllers_devices_are_told_apart` has every message), `cd devices && cargo test`.
- "port 51" and up in `[usbhid]`, `[usbstorage]` and `[usbserial]` lines is the second controller's port 1 and up, "port 101" the third's, "port 151" the fourth's (50 apart since K76 step 2, `usb::class::controllers::PORTS`; "port 101" was the second's when there were two).
- By hand: on a real PC, a keyboard in every port in turn (`docs/milestones/real-pc-list.md`).

---

## 823 · Any disk on a SATA controller can be the system's (sata-disks-1: K9, K12)

[The entry](journal/823-sata-disks-1.md)

- Automated: `make satainstall64-test` (in `make test64`): `stickinstall64-test`'s four machines with both disks on a q35's SATA controller, and the driver stalled and started again. Host: `cd ahci && cargo test` (`any_of_the_disks_can_be_the_first`, and the count in `a_controller_with_no_disk_is_told_by_reading_alone`), `cd usb && cargo test`.
- `[init] the system's disk is number N on its SATA controller` counts from 1, and is said only when it is not the first.

---

## 824 · Big disks: mounted in time, and a commit's work is what it changed (big-mount-1: K259, J118)

[The entry](journal/824-big-mount-1.md)

- Automated: `cd taajfs && cargo test --release` (the test builds compare the map with a walk of the whole tree at every commit). `bitmap::tests` holds the new map to a plain list of blocks, at every size where a byte or a page ends. `make stickinstall64-test` has the 1 TiB disk (a sparse file; about 300 MiB really written).
- By hand: `[fs] ready: ... mounted in N ms` at each start. On a real PC, note it (`docs/milestones/real-pc-list.md`).

---

## 825 · The PC's own disk, seen from the stick: installed systems, and Windows' files (mnt-disks-1: J67, J119)

[The entry](journal/825-mnt-disks-1.md)

- Automated: `cd taajfs && cargo test --release only_looked_at` (nothing on the disk changes); `cd fileserver && cargo test mounts` (the names, refused changes, installed over); `cd taajfs && cargo test --release partition` (the order, the EFI partition left out); `make mnt64-test` (the disk laid out as Windows does); `make stickinstall64-test` and `make satainstall64-test`: the marker file is read from the disk straight after the install and from the stick's next start, two writes are refused, and the superblocks are as they were.
- By hand: started from the stick beside an installed disk, `ls /mnt`, `ls /mnt/disk`.

---

## 826 · A hung init is started again (init-hang-1: E3, K147's rest)

[The entry](journal/826-init-hang-1.md)

- Automated: `make inithang64-test`: one CPU, and init hangs in a loop that never waits, twice. Meanwhile the shell writes a file, and `ls` is answered by the next init; a program in the background goes on; a service is stopped and started by the new init; `poweroff` stops them all in order. `cd servicefile && cargo test alive` (the limits); `cd protocols && cargo test` (the new request).
- By hand: `service stall init`, then type `ls`: it lists within about half a minute. `log` shows `[keeper] init does not answer - stopping it`.

---

## 827 · A running program keeps its services when the registry crashes (registry-hold-1: K147, K148)

[The entry](journal/827-registry-hold-1.md)

- Automated: `cd registry && cargo test` (a namespace described and made again; bytes that describe none); `make inithang64-test` (the registry crashed after init itself was started again).
- By hand: `with files namesurvive &`, `registry crash`, `write crashed yes`: it says `both namespaces answer as before`.

---

## 828 · A soak test that hurts its machine (soak-faults-1: K213, K214)

[The entry](journal/828-soak-faults-1.md)

- `make soak64 SOAK_MINUTES=12 SOAK_FAULTS=25` is a short one; a day is `SOAK_MINUTES=1440 SOAK_FAULTS=60`, on a machine of its own. `--kinds kill,power` gives only those faults. The report is `build/soak64.log.report`.

---

## 829 · With no memory left, the program that took it ends (memory-manager-1: K86)

[The entry](journal/829-memory-manager-1.md)

- Automated: `cd servicefile && cargo test memory`; `make memmanager64-test`, `make aarch64-memmanager-test` (256 MiB; memory taken five times, once by two programs together, while a quiet program keeps 40 MiB and uses the file service; then the same with memd stopped).
- By hand: `memuser grab`. The log says `[memd] no memory left: ... "memuser" ended`, and the shell goes on.

---

## 830 · A service stopped on purpose did not die of its request (crash-count-1: K148)

[The entry](journal/830-crash-count-1.md)

- Automated: `cd servicefile && cargo test`; `make tcp64-test`'s `netsurvive` has the service die twice of one request, refused the third time.

---

## 831 · A fault that happens (service-kill-1: K214)

[The entry](journal/831-service-kill-1.md)

- Automated: `make inithang64-test` (a service killed and started again, the shell refused); `make soak64 SOAK_MINUTES=20 SOAK_FAULTS=20`; `make faults64 FAULTS_RUNS=10`.
- By hand: `service kill dev`, then `service status dev`: `running, restarted once`.

---

## 832 · What Milestone 1's full test found (m1-fixes-1)

[The entry](journal/832-m1-fixes-1.md)

- Automated: `make aarch64-crashrec-test`, `make riscv64-test`, `make boot64-test`; `make -j4 kernel-riscv64 riscv64-disk` after `touch libc/c/*.c` for bug 2.
- By hand: nothing to see; no program or driver changed.

---

## 833 · The watchdog the firmware describes (watchdog-wdat-1: K223)

[The entry](journal/833-watchdog-wdat-1.md)

- Automated: `cargo test wdat` in `kernel/kernel64` (12); `make hang64-test` (three times a hung CPU: the TCO, a WDAT, a WDAT that points into memory); `make suspend64-test` (its fourth boot reads the watchdog's control register before, in and after a sleep).
- By hand: on a real PC, the log's `[watchdog]` line says which one is used, or why not.

---

## 834 · The tests by hand of Milestones 1 and 2, on a simulated PC (m2-manual-test-1)

[The entry](journal/834-m2-manual-test-1.md)

- Automated: `make handtest64-test`.
- By hand: the two pages.

---

## 835 · A disk that fails under a running machine (disk-gone-1: K215, K214)

[The entry](journal/835-disk-gone-1.md)

- Automated: `make diskfail64-test`; `cd fileserver && cargo test lost`, `cargo test resting`.
- By hand: `disk fail 10`, then `cat welcome`: an error. Ten seconds later it is there again.

---

## 836 · A system call that finds no memory waits for it, as a program's touch does (memory-wait-1: K86's rest)

[The entry](journal/836-memory-wait-1.md)

- Automated: `make memmanager64-test`, `make aarch64-memmanager-test`. The `calls` part looks for `memuser: call: 32 MiB written by the kernel, every page` and `[memory] ... a system call waited ... ms for memory, and went on`.
- By hand: `memuser hold &`, then `memuser call 32`. memd ends the holder, the call prints `32 MiB written`, and the log has the `[memory]` line.

---

## 837 · The kernel's log over the network, on a card of its own (netdebug-1: K225's first part)

[The entry](journal/837-netdebug-1.md)

- Automated: `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu netdebug:: pci::`; `make netdebug64-test`.
- By hand:
  1. `make run64 RUN_NIC=e1000` with the option is not possible (BIOS boots have no command line), so boot UEFI.
  2. Put `entry TheTaaJ | \kernel\kernel.elf | netdebug=10.0.2.15,10.0.2.2:6666` in the ISO's `\kernel\menu.cfg`.
  3. Run `tools/netdebug.py` in another terminal: the boot's log appears there as it does on the serial port.

---

## 838 · gdb over the network, on the kernel's own card (netdebug-2: K225's second part)

[The entry](journal/838-netdebug-2.md)

- Automated: `make netdebug64-test` (its third boot), `make gdb64-test`.
- By hand:
  1. Build the kernel with `--features gdb-stub`.
  2. Boot it under UEFI with `netdebug=10.0.2.15,10.0.2.2:6666`, QEMU's `-netdev user,id=d,hostfwd=udp:127.0.0.1:7777-:6667 -device e1000,netdev=d`.
  3. Run `tools/netdebug.py --gdb 1234 --kernel 127.0.0.1:7777`, then `gdb kernel64 -ex 'target remote :1234'`.

---

## 839 · A user's view of the disk (users-1: K108's first step)

[The entry](journal/839-users-1.md)

- Automated: `cd fileserver && cargo test view`.
- By hand: nothing yet; users-3 brings the log-in.

---

## 840 · Users and login (users-3: K108's third step)

[The entry](journal/840-users-3.md)

- Automated: `cd users && cargo test`; `make users64-test`.
- By hand: on a disk you can lose, `useradd me`, then `useradd guest`, and start again. Log in as guest: `ls /home` shows only guest, `cat /etc/users` is not there, `/tmp` is guest's own. `exit`, then log in as me: everything is there.

---

## 841 · A session's names: GIVE in the registry (users-2: K108's second step)

[The entry](journal/841-users-2.md)

- Automated: the host tests above (`registry`, `protocols`) and `make idl-check`. No boot test of its own: users-3 logs a user in. (Added at merge, 2026-12-16, by MaK-WSL: the testing notes need the section. The words are from the Tests section above.)

---

## 842 · The system disk's user slots (k109-1: K109's first step)

[The entry](journal/842-k109-1.md)

- Automated: `cd taajfs && cargo test` (`tests/slots.rs`); `make tfscheck`.
- By hand: `printf 'pw1' > a.pw; printf 'pw2' > b.pw`, then:
  - `tfstool --user ann --password-file a.pw mkfs sys.img 4096 --encrypt=users`;
  - `... put sys.img x a.pw`;
  - `tfstool --user ann --password-file a.pw slot-add sys.img bob b.pw`;
  - `tfstool --user bob --password-file b.pw ls sys.img`: x is listed;
  - `tfstool --user bob --password-file a.pw ls sys.img`: `wrong name or password`;
  - `tfstool ls sys.img`: asks for a key or a password.

---

## 843 · The system disk unlocked at the log-in (k109-2: K109's second step)

[The entry](journal/843-k109-2.md)



---

## 844 · C programs put at random, and debuggers told where (aslr-c-1)

[The entry](journal/844-aslr-c-1.md)

- `stepcheck`'s IMAGES line is in every boot's log, from the kernel's self-test, on x86-64 and AArch64.
- `clib` in `EXPECT_C`: "library: this program's code was put at random".

---

## 845 · A read during another thread's copy-on-write copy killed the program (cow-race-1)

[The entry](journal/845-cow-race-1.md)

- `threadcheck` prints "threadcheck: 64 pages of the program's own data copied on write while 3 threads read them (N rounds), all passed (cow-race-1)". Before the fix, a read in the gap killed the program: "user read at ...: not mapped".

---

## 846 · Copy-on-write audited for a Dirty COW (cow-audit-1)

[The entry](journal/846-cow-audit-1.md)

- An audit: no test of its own. The Dirty COW property is checked by the escape fuzzer (`escape64-test`, `aarch64-escape-test`) and `cow-race-1`'s test, as "What was checked" says. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `871-full-test-fixes-1.md`), with the parts that failed run again.

---

## 847 · The terminal waits for the settings service (term-wait-1)

[The entry](journal/847-term-wait-1.md)

- Automated: as in "The test" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `871-full-test-fixes-1.md`), with the parts that failed run again.

---

## 848 · Everything unmerged on one branch, for one full test (combined-m2-1)

[The entry](journal/848-combined-m2-1.md)

- Automated: the checks in "How I checked it" above (kernel64-test, netdebug64-test, crypt-root64-test and the rest), on the combined tree. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `871-full-test-fixes-1.md`), with the parts that failed run again.

---

## 849 · An update that does not come up is rolled back by itself (pkg-rollback-1)

[The entry](journal/849-pkg-rollback-1.md)

- `update64-test` boots each CPU nine times on one disk. Boot 5 is cut off on purpose: the script watches the log for `updated set is being tried` and sends `quit` to QEMU's monitor (`LOG.monitor`, there because the boot has KEYS). Both boot scripts make that socket, so the cut works the same on x86_64 and AArch64.
- Boot 9 waits up to 90 s (`see~~`) for `came up`, which comes 15 s after init's "up". On a slow host that is still well inside the wait.
- A `[pkgboot]` line in a boot that should be settled (boots 4 and 8) is a failure: a settled start says nothing.

---

## 850 · System updates, second step: a snapshot before each update, and its record (update-2, J102)

[The entry](journal/850-update-2.md)

- Automated: as in "Tests" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `871-full-test-fixes-1.md`), with the parts that failed run again.

---

## 851 · Signed programs, first step: the signed list and the check (k106-1, K106)

[The entry](journal/851-k106-1.md)

- Automated: as in "Tests" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `871-full-test-fixes-1.md`), with the parts that failed run again.

---

## 852 · A key ring per user (users-4: K108's fourth step)

[The entry](journal/852-users-4.md)

- Automated: as in "Tests" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `871-full-test-fixes-1.md`), with the parts that failed run again.

---

## 853 · M3's branches on one top (combined-m3-1)

[The entry](journal/853-combined-m3-1.md)

- Automated: as in "How I checked it" above, on the combined tree. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `871-full-test-fixes-1.md`), with the parts that failed run again.

---

## 854 · The kernel linked position-independent, and the UEFI loader relocates it (k135-kaslr-1)

[The entry](journal/854-k135-kaslr-1.md)

- Automated: as in "The test" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `871-full-test-fixes-1.md`), with the parts that failed run again.

---

## 855 · The kernel runs where the loader moved it, and the UEFI loader can move it (k135-kaslr-2)

[The entry](journal/855-k135-kaslr-2.md)

- Automated: as in "The test" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `871-full-test-fixes-1.md`), with the parts that failed run again.

---

## 856 · hibernate64-test: the resume wrote two words into a sleeping thread's stack (hib-fix-1)

[The entry](journal/856-hib-fix-1.md)

- Automated: `hibernate64-test`, 4 or more runs per point, because it failed 3 runs in 4 (Bugs above). Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `871-full-test-fixes-1.md`), with the parts that failed run again.

---

## 857 · The kernel at a random virtual address on every UEFI boot (k135-kaslr-3)

[The entry](journal/857-k135-kaslr-3.md)

- Automated: as in "Tests" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `871-full-test-fixes-1.md`), with the parts that failed run again.

---

## 858 · Switching off through the AML interpreter: `\_S5` evaluated, `\_PTS(5)` run (k13-s5-1)

[The entry](journal/858-k13-s5-1.md)

- Automated: as in "Tests" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `871-full-test-fixes-1.md`), with the parts that failed run again.

---

## 859 · escape's children may write to the kernel's log, and must (escape-log-1)

[The entry](journal/859-escape-log-1.md)

- Automated: `escape64-test` and `aarch64-escape-test` (Bugs above: the control without LOG fails, with the fix 0 escapes). Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `871-full-test-fixes-1.md`), with the parts that failed run again.

---

## 860 · A kept package list that can't be read: settled at every start, and said (pkgboot-kept-1)

[The entry](journal/860-pkgboot-kept-1.md)

- Automated: `pkg`'s host tests and `update64-test` with its automatic rollback boots (Bugs above). Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `871-full-test-fixes-1.md`), with the parts that failed run again.

---

## 861 · Tab completes users' names, for an administrator only (k267-users-1)

[The entry](journal/861-k267-users-1.md)

- Automated: as in "Tests" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `871-full-test-fixes-1.md`), with the parts that failed run again.

---

## 862 · The file chooser kept to the session's own view, and started in its home (chooser-session-1)

[The entry](journal/862-chooser-session-1.md)

- Automated: as in "Tests" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `871-full-test-fixes-1.md`), with the parts that failed run again.

---

## 863 · K135 in the BIOS loader: a BIOS boot runs the kernel at a random place too (k135-bios-1)

[The entry](journal/863-k135-bios-1.md)

- Automated: as in "Tests" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `871-full-test-fixes-1.md`), with the parts that failed run again.

---

## 864 · RISC-V's disk and PCI boots in the regular test list (rv-tests-1)

[The entry](journal/864-rv-tests-1.md)

- Automated: as in "Tests" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `871-full-test-fixes-1.md`), with the parts that failed run again.

---

## 865 · Two threads racing one call's buffers: the racing-buffers fuzzer (race-1)

[The entry](journal/865-race-1.md)

- Automated: as in "Tests" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `871-full-test-fixes-1.md`), with the parts that failed run again.

---

## 866 · A background job that asks for the keyboard is stopped and said (SIGTTIN), and why TheTaaJ needs no kernel process groups (k45-ttin-1)

[The entry](journal/866-k45-ttin-1.md)

- Automated: as in "Tests" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `871-full-test-fixes-1.md`), with the parts that failed run again.

---

## 867 · What a flat battery does: `power.critical`, warned, then the action, then off (battery-critical-1)

[The entry](journal/867-battery-critical-1.md)

- Automated: as in "Tests" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `871-full-test-fixes-1.md`), with the parts that failed run again.

---

## 868 · Resuming a keyring image after log-in: why it was not built, and the design proposed (k245-resume-design-1)

[The entry](journal/868-k245-resume-design-1.md)

- A design only, with nothing built and no test. The boot test it will need (a `hibernate-test` disk) is in its steps above.

---

## 869 · The screen-off time kept across boots (settings-kept-1: K244), and why the volume is not yet (K237)

[The entry](journal/869-settings-kept-1.md)

- Automated: as in "Tests" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `871-full-test-fixes-1.md`), with the parts that failed run again.

---

## 870 · The imaged tests' chello linked at a fixed address again (imaged-fix-1)

[The entry](journal/870-imaged-fix-1.md)

- Automated: `imaged64-test` and `aarch64-imaged-test` ("How I checked it" above). Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `871-full-test-fixes-1.md`), with the parts that failed run again.

---

## 871 · What the full test of the night stack found (full-test-fixes-1)

[The entry](journal/871-full-test-fixes-1.md)

- Automated: the parts above, then a full `make test64`, then `make test64-again` for the parts that failed.
- Three self-tests should tolerate a host stall rather than be rerun: the serial self-test's 50-tick limit, logspace's flood and audio64's recording. They are open in MaK-WSL's list.

---

## 872 · What a name was found to be, kept under the bytes it was read from: lookups and reads twice as fast (j115-1)

[The entry](journal/872-j115-1.md)

- `cd taajfs && cargo test cache`: the name cache's tests.
- `make smallfiles64-test QUICK=1 TIMES=1`: the small-file benchmark (1000 files).
- Automated: Then the full test of 2026-12-16 on `full-1216` (TheJat-WSL), with the parts that failed run again.

---

## 873 · The disk's waits in the file service's timings: a commit is two writes at ~180 µs and two flushes at ~50 (j115-2)

[The entry](journal/873-j115-2.md)

- `make smallfiles64-test QUICK=1 TIMES=1`: the disk wait's timing shows in its numbers.
- `cd taajfs && cargo test`.
- Automated: Then the full test of 2026-12-16 on `full-1216` (TheJat-WSL), with the parts that failed run again.

---

## 874 · A commit's record: the superblock goes with its tree, one flush a commit, not two (j115-3)

[The entry](journal/874-j115-3.md)

- `cd taajfs && cargo test`: commit records (TaajFS version 22, feature bit 256): written, replayed after a crash, refused when torn.
- `make smallfiles64-test QUICK=1 TIMES=1`: one flush for each commit. `make test64` covers the rest of the file system's boots.
- Automated: Then the full test of 2026-12-16 on `full-1216` (TheJat-WSL), with the parts that failed run again.

---

## 875 · The browser's protocol in crates: `http` (POST, forms, keep-alive, redirects) and `cookies` (RFC 6265); browse switched to them (k235-1)

[The entry](journal/875-k235-1.md)

- `cd http && cargo test`, `cd cookies && cargo test`. `make bigendian-cookies`: the cookie jar under Miri as s390x.
- `make browse64-test`: browse fetches pages, posts a form and keeps cookies, all through the crates.
- Automated: Then the full test of 2026-12-16 on `full-1216` (TheJat-WSL), with the parts that failed run again.

---

## 876 · Git over HTTP and HTTPS: `git-remote-http`, TheTaaJ's own remote helper; the `gitwire` crate; the `http` client streams (k260-1)

[The entry](journal/876-k260-1.md)

- `cd gitwire && cargo test`; `cd http && cargo test`.
- `make githttp64-test`: git clone, fetch and push over HTTP(S) to a server on the host. Also `make pipe64-test git64-test make64-test libc-test` (posix_spawn's stdin).
- By hand: run `git-http-host.py` (the boot test's host side, `git http-backend` behind it), then on TheTaaJ `git clone` its URL, commit, `git push`, `git fetch`.
- Automated: Then the full test of 2026-12-16 on `full-1216` (TheJat-WSL), with the parts that failed run again.

---

## 877 · Email: the `mail` crate and the `mail` program - SMTP and IMAP over TLS (k236-1, K236)

[The entry](journal/877-k236-1.md)

- `cd mail && cargo test`: messages, headers and MIME parts.
- `make mail64-test`: the mail program sends over SMTP and reads over IMAP, both over TLS, to servers on the host (`scripts/mail-host.py`, the tls crate's test chain for taaj.test).
- Automated: Then the full test of 2026-12-16 on `full-1216` (TheJat-WSL), with the parts that failed run again.

---

## 878 · Opus: the `opus` crate (RFC 6716 with RFC 8251, Ogg Opus by RFC 7845), checked against the RFC's test vectors; `play` plays Ogg Opus files (k238-1)

[The entry](journal/878-k238-1.md)

- `cd opus && cargo test --release`, with `OPUS_VECTORS=` naming the RFC 8251 vectors (`tools/opus-vectors.sh` fetches them) for all 12.
- Automated: Then the full test of 2026-12-16 on `full-1216` (TheJat-WSL), with the parts that failed run again.

---

## 879 · Opus in the boot test: audio-test.sh's last step plays an Ogg Opus file (k238-2, K238)

[The entry](journal/879-k238-2.md)

- `make audio64-test`: the Opus step is the last one, after the media player is closed (a 1 s tone).
- By hand: `play song.opus`.
- Automated: Then the full test of 2026-12-16 on `full-1216` (TheJat-WSL), with the parts that failed run again.

---

## 880 · Vorbis and MP3: two decoders, and `play` plays both (k238-3, K238)

[The entry](journal/880-k238-3.md)

- `cd vorbis && cargo test --release`, `cd mp3 && cargo test --release`: 16 and 17 files, matched against libvorbis's and libmpg123's own decoding.
- `make audio64-test`: 14 sounds now, the Ogg Vorbis and MP3 steps after Opus.
- By hand: `play song.ogg`, `play song.mp3`.
- Automated: Then the full test of 2026-12-16 on `full-1216` (TheJat-WSL), with the parts that failed run again.

---

## 881 · The input methods' big dictionary: `imedict`, made from Unicode's Unihan (k234-1, K234)

[The entry](journal/881-k234-1.md)

- `cd imedict && cargo test` and `cd tools/mkimedict && cargo test`: the dictionary's format and its generator from Unihan.
- Automated: Then the full test of 2026-12-16 on `full-1216` (TheJat-WSL), with the parts that failed run again.

---

## 882 · The input methods use the big dictionary: `ime` reads `imedict` (k234-2, K234)

[The entry](journal/882-k234-2.md)

- `cd input && cargo test`: ime with the dictionary (pinyin, kana pages, F9 hanja). `make bigendian-input`: the same under Miri as s390x.
- `make gui64-test`: types `echo 你好拽` and `衆가か日本中` through ime.
- By hand: in the terminal, switch the input method on (Ctrl+Space), type `zhuai`, pick 拽.
- Automated: Then the full test of 2026-12-16 on `full-1216` (TheJat-WSL), with the parts that failed run again.

---

## 883 · The sandbox-escape fuzzer's file step: a user's view, tried every way out (escape-files-1, K248)

[The entry](journal/883-escape-files-1.md)

- `make viewescape64-test` and `make aarch64-viewescape-test`: the fuzzer tries every way out of a user's view; it passes with 0 escapes, and a leak planted on purpose is caught.
- By hand: log in as a user and try `cat` on another home or a path in `etc/private`: no word, no name, not even whether it exists.
- Automated: Then the full test of 2026-12-16 on `full-1216` (TheJat-WSL), with the parts that failed run again.

---

## 884 · The sandbox-escape fuzzer's network step: a connection, a listener and a socket, tried every way out (escape-net-1, K248)

[The entry](journal/884-escape-net-1.md)

- `make netescape64-test` and `make aarch64-netescape-test`: the fuzzer's network step (a program given only some of the network's rights); it passes with 0 escapes. A planted leak is caught.
- `make viewescape64-test`: run again after the command-line fix (both programs read their command line once).
- Automated: Then the full test of 2026-12-16 on `full-1216` (TheJat-WSL), with the parts that failed run again.

---

## 885 · TPM 2.0 sealing: the `tpm2` crate - a secret sealed to PCR values, tested against swtpm (k182-2)

[The entry](journal/885-k182-2.md)

- `cd tpm2 && cargo test`: the TPM 2.0 commands and sealing to PCRs, against swtpm when the host has it (otherwise those tests say they were skipped). The test is also in `make kernel64-test`'s host list.
- Automated: Then the full test of 2026-12-16 on `full-1216` (TheJat-WSL), with the parts that failed run again.

---

## 886 · The TPM, driven: ACPI's TPM2 to `tpmd` and a sealed secret (tpmd-1, K182)

[The entry](journal/886-tpmd-1.md)

- `make tpm64-test` (needs swtpm): tpmd starts and answers; `tpmcheck` gets random bytes and the PCRs.
- Superseded by k182-3's allow-list: test it through k182-3.
- Automated: Then the full test of 2026-12-16 on `full-1216` (TheJat-WSL), with the parts that failed run again.

---

## 887 · The system keyring sealed to the TPM (k182-3, K182)

[The entry](journal/887-k182-3.md)

- `cd keyring && cargo test` (and `--features audited`): the TPM copy's format and its checks.
- `make tpm64-test` and `make keyringtpm64-test`: they need swtpm (otherwise they pass with a "skipped" line, which does not count). keyringtpm64 boots four times; the third uses `-bios bios.bin`, so PCR 0 changes and the copy must be refused.
- By hand, with swtpm: `keyring tpm seal`, `reboot`: the ring unlocks without a passphrase. `tpmcheck` lists the PCRs, and the refusals for what it may not ask.
- Automated: Then the full test of 2026-12-16 on `full-1216` (TheJat-WSL), with the parts that failed run again.

---

## 888 · keyd's part of K245's resume after log-in (k245-keyd-1)

[The entry](journal/888-k245-keyd-1.md)

- `cd keyring && cargo test`: a user's hibernation key is their ring's alone.
- `make keyring64-test users64-test hibernate64-test`. The new requests (HibernateUser, WaitUser) are booted only once MaK-WSL's `hibernate resume --keyring` uses them.
- Automated: Then the full test of 2026-12-16 on `full-1216` (TheJat-WSL), with the parts that failed run again.

---

## 889 · Signed programs, second step: the shell checks before it grants (k106-2, K106)

[The entry](journal/889-k106-2.md)

- `make signcheck64-test`: three boots. A disk whose /bin/ls is another program's bytes, run with no grants; a key trusted while the shell runs (the unsigned ls loses its names); the key removed (the names come back).
- `make packages64-test repo64-test update64-test keyring64-test`: their disks sign the programs they put in /bin with the key the disk trusts.
- By hand: `pkgtool sign-bin` a program with a key the machine does not trust, put it in /bin: it runs, but with no grants from its manifest.
- Automated: then the full test of the branch that brings it to main.

---

## 890 · Per-user keys: a user's files sealed with their own key (k184-2, K184)

[The entry](journal/890-k184-2.md)

- `cd taajfs && cargo test --test user_keys`, `cd fileserver && cargo test --test user_keys`, `cd keyring && cargo test`.
- `make user-keys64-test`: three boots on one disk. bob's files are sealed with his own key; an administrator sees them but is refused them as locked while he is logged out; on the host, the disk's own key does not open them.
- By hand: make a user with a home on an encrypted system disk, log in, write a file, log out, and log in as another user: the file is there but cannot be read.
- Automated: then the full test of the branch that brings it to main.

---

## 891 · A user's key kept until their last session ends (k184-3, K184)

[The entry](journal/891-k184-3.md)

- `cd fileserver && cargo test --test user_keys` and `cd taajfs && cargo test --test user_keys`.
- `make user-keys64-test`: one session's key given and taken back, as before.
- By hand (two terminals): log in as one user on both, log out of one; the other still reads the user's files. Log out of the second: they are Locked.
- Automated: then the full test of the branch that brings it to main.

---

## 892 · Signed programs on the run disks and the stick (k106-3, K106)

[The entry](journal/892-k106-3.md)

- `make run-disk` (or `make run64`): it ends with "build/taaj-disk.img: N programs in /bin/signed".
- By hand: `make run64`, then `ls /` and `cat /etc/hosts`: programs have their names. A program copied into `/bin` on TheTaaJ itself runs with no names, and the shell says so.
- `make cput C=NAME`: the program just built is put on the run disk and the list signed again, naming that file (chello, already one of the disk's programs, kept the count at 147 and its entry is the new file's).
- Automated: then the full test of the branch that brings it to main.

---

## 893 · Where a small file's time goes after j115-3: one commit, not two, gains nothing (j115-4, J115)

[The entry](journal/893-j115-4.md)

- `cd fileserver && cargo run --release --example commitblocks`: the table above. The kinds and their counts should match it on any machine.
- `make smallfiles64-test QUICK=1` (`TIMES=1` for fs's timings) to compare after a change to fs or TaajFS. Run it three times each way: one run's number varies by up to a fifth.
- Automated: the example builds with `cargo test` in fileserver (examples are built); the full test of the branch that brings it to main.

---

## 894 · tpm2's swtpm tests no longer cross each other (tpm2-ports-1, K182)

[The entry](journal/894-tpm2-ports-1.md)

- `cd tpm2 && cargo test --lib`, run 30 times on the old code: 9 runs failed. On the new code 50 times: 0 failed (15 tests each time, swtpm 0.10.1 installed).
- Without swtpm installed the tests are skipped as before.
- Automated: `kernel64-test` runs these tests; `RUST_TEST_THREADS=1` is no longer needed.

---

## 895 · The escape fuzzer through the keyring: any program could stop keyd, and now cannot (keyescape-1, K248, K182)

[The entry](journal/895-keyescape-1.md)

- `make keyescape64-test` and `make aarch64-keyescape-test` (KEYESCAPE_ARGS, default `6 20 1`): the last line must be `keyescape: done - 6 programs with keyring (3 with the ring locked), ... 0 escapes, 0 odd`, with no ESCAPE line, and keyd must not be started again (`[keyd] ready` once).
- The final runs, x86-64 and AArch64 alike: 16787 probes (4607 answered Ok, 11020 refused), at most 510 keys held by one child, 0 escapes, 0 odd. Per child: 1 check while an unlocked child ran (at its hold), 10 or 11 while a locked one did.
- The two mutations above, each run once: caught, as said.
- `keyring64-test`, `keyringtpm64-test` and `user-keys64-test` pass with the new limits.
- Automated: both tests are in the test64 list.

---

## 896 · The escape fuzzer through the settings: one message from any program stopped settingsd, and now cannot (settingsescape-1, K248, K150)

[The entry](journal/896-settingsescape-1.md)

- `make settingsescape64-test` and `make aarch64-settingsescape-test` (SETTINGSESCAPE_ARGS, default `6 20 1`): the last line must be `settingsescape: done - 6 programs with settings, ... the marker set N times, 0 escapes, 0 odd`, with no ESCAPE line and no "settingsd ended with code".
- The final runs. Each child was checked while it held its watches (1 to 3 checks while it ran), with 0 escapes and 0 odd:
  - x86-64: 15813 probes (4687 answered Ok, 8876 refused, 0 unanswered), at most 191 watches kept for one child, the marker set 18 times;
  - AArch64: 15819 probes, at most 192, set 25 times. One fewer on x86-64: another program's watch on "settings" held one of the 192, the share per program noted above.
- **The old settingsd**, with the fuzzer: "settingsd ended with code 0 - restarting it", three times.
- **One mutation:** the share kept for settings.change taken away (LOOK_WATCHERS_MAX as WATCHERS_MAX). Caught in all six children: "a watch on settings.change was not kept while the child ran: ... as many watching as settingsd keeps".
- **The tests that use settingsd pass with the fix:** boot64-test (it counts settingsd's channels), screenoff64-test, thermal64-test and edit64-test.
- Automated: both tests are in the test64 list.

---

## 897 · A bad metadata block is mended when it is read, not only by a scrub (j116-mend-1, J116)

[The entry](journal/897-j116-mend-1.md)

- `cargo test` in taajfs: 349 tests and the 39 integration tests pass. `a_damaged_metadata_block_is_read_from_its_copy_and_mended` now checks that each damaged block equals its copy after a read, that a second read mends none, and that the check and repair still find blocks damaged again afterwards. Two older tests expected the scrub to mend a block they had already read, so now it mends 0 and the read mended 1.
- **Mutations, each run on its own test:** each one failed its test.
  - the "tree uses the block" check removed (the test had to pick a free block whose copy's place is in use, so that only this check stops the write);
  - the "tree uses the copy" check removed;
  - the mend call removed;
  - the walks allowed to mend.
- `tools/coverage.py taajfs`: 95.9%, floor 95.
- fileserver's 206 tests pass.
- **`scrub64-test`** now damages three blocks: d's directory block, kept.txt's inode, and the inode of unread.txt, which nothing reads. It expects `cat d/kept.txt` to mend two as they are read, the scrub to mend the third ("1 mended"), the file service to say "2 mended as read since mounted", and fsck to be clean with each block equal to its copy. Passed: "[fs] scrubbed: 29 pairs, 1 mended, 0 lost, 0 unknown; 1 steps in 7 ms, the longest 7940 us; 2 mended as read since mounted".
- boot64-test passed.

---

## 898 · The public web's roots on the disk: browse reads example.com, Wikipedia and GitHub over HTTPS (https-roots-1, K235, K260)

[The entry](journal/898-https-roots-1.md)

- `make roots` must keep 108 and name the four it leaves out.
- `make browse64-test` and `make githttp64-test` must pass.
- By hand, on a run disk with the network: `browse https://example.com/` shows "Example Domain".

---

## 899 · git logs in over HTTP: the address's `user:password@`, or git's credential helpers (git-login-1, K260)

[The entry](journal/899-git-login-1.md)

- **`githttp64-test`.** The HTTPS server keeps `/private/` for the login me / se@cret, answering 401 with `WWW-Authenticate: Basic`. The machine:
  - clones `https://me:se%40cret@taaj.test:PORT/private/origin.git`. The server saw a 401 without a login, then the fetch with it;
  - clones with `git -c credential.helper="store --file=/g/creds"`, where git-credential-store runs through /bin/sh, now on the test disk;
  - with a wrong password: "did not take the login for me", and the server logged "401 wrong login";
  - with no login and no helper: "asks to log in ... terminal prompts disabled".

  The earlier HTTP and HTTPS clone, pushes and fetch still pass. Passed.
- `cargo test` in http: 28 tests pass, including the new one.
- browse never sets Authorization, so the http change does not reach it. browse64-test was not rerun for this branch.

---

## 900 · browse takes gzip and deflate: Content-Encoding undone, a bomb refused (browse-gzip-1, K235)

[The entry](journal/900-browse-gzip-1.md)

- **image:** 4 new tests, 28 in all, pass:
  - CRC-32's check value (0xCBF43926 for "123456789");
  - a plain member, and one with every optional field (made by hand, read by Python's gzip);
  - bytes after the member;
  - each damage refused: magic, method, reserved flags, header CRC, trailer CRC, length, a cut at 8 places, too big;
  - deflate both ways.

  Three mutations each failed a test: the CRC check, the length check, and FEXTRA's skip.
- **`tools/fuzz.sh run 300 png`:** 5 minutes, 3 jobs, 0 crashes.
- **`browse64-test`:** the host serves:
  - `/gz`: 46050 bytes of page, gzipped only if asked. browse asked "gzip, deflate" and showed "Gzipped - TheTaaJ", 46050 bytes;
  - `/deflate`: shown, 11551 bytes;
  - `/bomb`: 3 MiB of spaces in 3 KiB, refused, "larger than this reader takes";
  - `/br`: "sent in an encoding browse cannot read (br)".

  Passed, with everything it checked before.
- **By hand**, example.com and www.wikipedia.org again over the real network: the same pages, 577 and 122176 bytes. Wikipedia's page read in 598 ms against 834 ms before. That fits gzip on the wire, but the log says the bytes after decoding, so this is not proof.

---

## 901 · A small file's commit on the CPU: a block summed once while the cache keeps it (j115-5, J115)

[The entry](journal/901-j115-5.md)

- **taajfs:** 3 new tests, 352 + 39 in all, pass:
  - `a_check_is_kept_only_for_the_bytes_it_matched`;
  - `a_block_let_go_is_summed_again_from_what_the_device_holds` (eviction, `read_medium`, `forget_cached`, with the device damaged underneath);
  - `every_superblock_of_version_8_checks_its_free_map_even_in_the_commit_that_raises_it`.

  The 12 tests of damaged blocks and their copies pass unchanged.
- **Five mutations, each caught:**
  1. a check kept over new bytes;
  2. any kept check answering;
  3. a mismatch kept;
  4. the volume taking a failed checked read (12 tests fail);
  5. `written_check` trusting `write` below version 8.
- **fileserver:** 206 pass. `make coverage`: every crate at or above its floor.

---

## 902 · Discards gathered and sent together: a remove no longer pays a request to the disk (j117-batch-1, J117)

[The entry](journal/902-j117-batch-1.md)

- **taajfs:** 353 + 39 pass.
  - **New, `small_removes_wait_and_are_told_together_in_fewer_requests`:** 120 files removed one commit each, told at each commit and then in batches, both on `Watched`, which checks each discard against both slots' trees as `check` walks them. One a commit sent **185 requests**. Batched sent **3**, the first after 72 removes. The same **358** free blocks were told in the end, and the volume checks clean.
  - **`a_discard_comes_after_both_trees_let_go_and_every_write_is_durable`** runs at batches 1 (with its whole-volume trims), 4 and 16 (without trims, so every discard is a batch's). Each batched run told more than 100 blocks, every one checked. At 256 these few files free the same blocks over and over, and the set never reaches 256 different ones. The test above covers that size.
  - **`blocks_a_commit_frees_are_discarded_at_the_next_commit_if_still_free`** sets batch 1 and checks what it did.
- **Four mutations, each caught:**
  1. blocks the fallback tree has, told (the trees' walk fails);
  2. the batch ignored, telling at every commit;
  3. nothing ever told;
  4. `set_discard_batch` ignored.
- **fileserver:** 206 pass.
- **`trimdisk64-test`** passed. On blk and on NVMe, 495 of the pattern's 512 blocks are zeros again, as before (a 2 MiB file is over the batch, so it is told at the next commit), and fsck is clean.
- **`QUICK=1 TIMES=1 smallfiles64-test`** passed. The discard wait per REMOVE:
  - files of 0 B: **1.2-3.2 µs (0.0 requests)**, where the run before this change had 46-56 µs (1.0-1.2);
  - the later phases: 0.6-26 µs (0.0-0.5). Files of data free blocks that stay free, and those batch into more runs.

  I kept only the 0 B lines of the run before, so the other phases have no before-number here. The summary's "removed" went from 439, 441 and 492 µs to 393, 405 and 417 µs. But "made", which involves no discard, moved by up to 15% between the same two runs, so that column alone proves nothing. The discard wait is the direct measure.

---

## 903 · Tonight's items' rows made true: J116 and J117 done, J115's and K235's steps noted (rows-true-2)

[The entry](journal/903-rows-true-2.md)

- `python3 tools/lanes-check.py`: "142 open items; 132 rows in 14 lanes; 22 named as not in a lane", and "every open item is in one lane".
- Each entry cited was checked against its journal's title.

---

## 904 · libc's terminal: getpass reads the keyboard, never a pipe; /dev/tty read-write is the terminal (j65-tty-1, J65)

[The entry](journal/904-j65-tty-1.md)

`dev.c` (handles-test), 29 checks, 6 new:

- **in the program, started at the shell (the keyboard its input):**
  - /dev/tty read-write is a terminal with F_GETFL O_RDWR;
  - it writes to the screen;
  - it polls writable;
  - /dev/tty to read is the keyboard;
- **in a child whose input is a pipe holding "secret" (one check of five steps, numbered 2 to 6, the failing step's number as its exit code):**
  - /dev/tty read-write gives ENXIO;
  - to read gives ENXIO;
  - to write is still the screen;
  - `getpass` returns NULL with ENXIO;
  - and "secret" is still in the pipe to be read.

Results:

- **`handles64-test`** passed ("dev: 29 checks, all passed"), and so did **`aarch64-handles-test`**.
- **`githttp64-test`** passed: logins by address and by helper; a wrong password and none refused.
- **The bug put back** (getpass reading standard input, `dup(STDIN_FILENO)` for the open): handles64-test failed, "dev: failed: with a pipe for its input: no /dev/tty to read, and getpass reads no pipe (errno: the step) (errno 5)", which is step 5, getpass. Then the change was restored and rebuilt.

---

## 905 · git on the disk a machine runs from: a public repository cloned over HTTPS (git-disk-1, K260)

[The entry](journal/905-git-disk-1.md)

**Tested by hand.**

A copy of the run disk was booted with QEMU's user network, trusting only the roots `make roots` puts on it (https-roots-1). At the shell:

- `git --version`: "git version 2.56.1";
- `git clone https://github.com/octocat/Hello-World hello; echo cloned:$?`: "Cloning into 'hello'...", then "cloned:0";
- `cat hello/README`: "Hello World!".

The commit count asked for after it is not in the log: the boot ended first. The script is not a test in the suite, because it needs the internet.

---

## 906 · Where fs's open(O_CREAT) goes on TheTaaJ, and a parse of a whole directory each 0 B file paid (j115-6, J115)

[The entry](journal/906-j115-6.md)

- **A new test:** `a_second_read_keeps_every_name_only_when_it_finds_its_name`.
  - Before the fix it failed: a miss kept 9 answers, not 5.
  - A mutation that never keeps the chain fails it too.
- **Suites:** taajfs 354 + 39 tests pass; fileserver 206 pass.
- **On TheTaaJ:** smallfiles64-test QUICK TIMES passed, and so did fscpu's runs.

---

## 907 · opt-level 3 for the file service measured on TheTaaJ: no faster (j115-7, J115)

[The entry](journal/907-j115-7.md)

- A comment changed; nothing else. The user programs were built again at "s" (fs 1376576 bytes, as before).

---

## 908 · Three rows marked Done: K209, J119, E3 (rows-true-3)

[The entry](journal/908-rows-true-3.md)

`tools/lanes-check.py`: "139 open items; 129 rows in 14 lanes; 22 named as not in a lane", every open item in one lane.

---

## 909 · tlsserve and ssh signed on their test disks: four boot tests broken by K106 (k106-tests-1, K106)

[The entry](journal/909-k106-tests-1.md)

On this stack, with ssh-rekey-1's changes in the tree: tls64-test, aarch64-tls-test, ssh64-test and aarch64-ssh-test passed.

---

## 910 · ssh: new key exchanges when the server asks, and the command's bytes as they come (ssh-rekey-1, K185)

[The entry](journal/910-ssh-rekey-1.md)

- **Host:** 3 new tests and one changed; 29 tests in all, passing.
  - **A new exchange, twice in a row,** with every method and cipher that matter, strict or not. Input typed in the middle is held until our NEWKEYS, then sent before EOF in the new keys. The output before, between and after arrives whole.
  - **A host key that changes** in a later exchange: the connection ends, and the server is told why in the old keys, with no NEWKEYS.
  - **Out of place:** data from the server in the middle of an exchange, and a second KEXINIT before the first ends.
  - **The test server now behaves as OpenSSH's does:** its later KEXINIT has no strict marker, and it keeps the first exchange's session id.
- **Six mutations, all caught:**
  - nothing held during the exchange;
  - strictness taken from the later KEXINIT;
  - the host key not compared;
  - our sequence numbers not reset at the later NEWKEYS;
  - theirs not reset;
  - anything taken in the middle of the exchange.
- **Boot tests:**
  - ssh64-test and aarch64-ssh-test gained a third sshd, with `RekeyLimit 32K` and `LogLevel DEBUG` on the first sshd's host key. ssh -v runs a script there that sends 300000 zero bytes.
  - Both passed: "ssh: 300000 bytes of output, 10 new key exchanges the server asked for". sshd sent 11 KEXINITs.
  - The test also checks sshd's count: at least three.
- **By hand, first:** with the same sshd, 300000 bytes of text (`yes`) came through 10 new exchanges, and ssh exited 0. The serial log could not keep up with the console (226272 bytes missing), which is why the test sends zeros, which the console doesn't show.
- **The fuzz crate** still compiles (`cargo check --all-targets`).

---

## 911 · ssh: known_hosts' hashed names and patterns (ssh-hosts-1, K185)

[The entry](journal/911-ssh-hosts-1.md)

- **Two new tests;** 31 in the crate, all passing.
  - **OpenSSH's own lines:** `ssh-keygen -H` (OpenSSH 10.2) hashed "example.org" and "[10.0.2.2]:2222" with a new key. Both are found, in any case. The other port, and another host, are not.
  - **A hash with one bit changed, a short salt, a field cut short, and a hashed field in a list** name nothing. The first version of the test changed only a base64 padding bit, which decodes to the same bytes; it was caught by the test failing and fixed.
  - **Patterns:** `*.example.org,!bad.example.org`, `10.0.2.?` and `[10.0.2.2]:*` against matching and non-matching hosts. A table of 12 cases checks `*` and `?` directly.
- **Six mutations, all caught:** the name not lowered before hashing; `!` ignored; no backtracking; trailing `*` not matching empty; `?` not matching any character; the hash not compared.
- **The image builds;** ssh64-test passed (its known_hosts lines are plain, through the new code).

---

## 912 · K182 marked Done (rows-true-4)

[The entry](journal/912-rows-true-4.md)

lanes-check: 138 open items; 128 rows in 14 lanes; every open item is in one lane.

---

## 913 · The SSH server's protocol, in the `ssh` crate (sshd-1, K185)

[The entry](journal/913-sshd-1.md)

- **The crate's: 51, all passing, also with `--features audited`.** 22 are new in server/tests.rs and one in kex.rs.
  - **One message at a time,** over plain packets on a server set past the exchange:
    - a signed key, then let in;
    - a key asked about (PK_OK), then signed;
    - bad signatures refused without asking: another key's, another session's, a blob of another type, a byte more;
    - other methods and key types; the sixth refusal; "none" not counted;
    - the user and service fixed; nothing before authentication;
    - one session only; exec once and the rest refused; a refused command closing the channel;
    - output in the window, then EOF, status and close; the window's overflow;
    - input given back, too much input, data after EOF; the client closing first;
    - global requests; DISCONNECT; an unknown kind answered UNIMPLEMENTED;
    - stray messages before a strict KEXINIT and inside a strict exchange; bad version lines;
    - `AHEAD`.
  - **A new exchange done by hand as a client would**, strict and not:
    - our KEXINIT; the output and a window adjustment held;
    - the reply's signature checked; the keys derived from the first session id;
    - the held packets opened in the new keys at the right sequence number (0 under strict, 12 otherwise);
    - the client's packets taken in its new keys.
  - **Our client against our server in memory:** a command's output, errors and status; 6 MiB out and 2 MiB in through both windows; a key refused; a command refused; a client whose signature isn't its key's. With the audited suite on either side as well.
  - kex.rs: the server chooses in the client's order; the server's own marker from a client means nothing; our two KEXINITs agree with each other, strict both ways.
- **OpenSSH 10.2p1's `ssh` against our server** (tests/openssh_server.rs): the server runs in a thread on a free port, with keys from ssh-keygen. The client checks the host key against a known_hosts holding the server's line (`StrictHostKeyChecking=yes`). With our suite and with the audited one, passed:
  - **all three methods with both ciphers;**
  - **an error line and status 7**, as the client shows them;
  - **3 000 000 bytes with `RekeyLimit=64K`**, every byte in place, through 10 or more new exchanges the client asked for (24 in one run);
  - **5 MB of input** echoed back whole;
  - **a key not let in:** "Permission denied (publickey)", status 255;
  - **a host key not the known one:** the client refuses it.

  The server's accept has a deadline, so a client that never comes fails the test and can't hang it. `SSHD1_VERBOSE=1` runs the client with -vv, which is how the late KEXINIT was found.
- **18 mutations, all caught by the crate's own tests:**
  - the signature not checked; the session id not in what is signed;
  - either direction's sequence number not reset;
  - a stray message let through; the user allowed to change;
  - one try more; "none" counted;
  - nothing held during an exchange; a new session id each exchange; strictness from a later KEXINIT;
  - no `AHEAD`; the window not checked; the exit before the output;
  - the server's order chosen; the two directions' keys swapped;
  - a second session allowed; a refused command left open.
- **Fuzzing:** the ssh target now feeds a server from the first byte, and after a good version line. That covers the client's KEXINIT and its share, including an ML-KEM key of its choosing. Seeded with OpenSSH's client's first 1610 bytes. `tools/fuzz.sh run 600 ssh` (FUZZ_JOBS=2): 600 s, coverage 1375, a corpus of 608, no crashes.

---

## 914 · sshd on TheTaaJ: OpenSSH's ssh logs in from the host (sshd-2, K185)

[The entry](journal/914-sshd-2.md)

**Test: `sshd64-test` and `aarch64-sshd-test` (kernel64/scripts/sshd-test.sh).**

**Setup:** the disk has sshd from its list. The script puts a host key and authorized_keys on it, made with ssh-keygen. The machine runs `sshd -h /hostkey -a /authorized_keys -n 6`. QEMU forwards a free port on this host to the machine's 2222.

**Six connections from OpenSSH 10.2's ssh,** each with StrictHostKeyChecking=yes against the host key's line. Both passed:

| Connection | Seen |
|---|---|
| `echo hello from TheTaaJ` | the line, status 0 |
| `exit 3` | status 3 |
| `cat` with 100 KB of random input | the same bytes back |
| `yes 0123456789 \| head -c 300000`, `-o RekeyLimit=32K` | the same 300000 bytes; sshd: **8 new key exchanges** on x86_64, **9** on AArch64 |
| a key not in authorized_keys | status 255, "Permission denied (publickey)"; sshd logs it refused |
| `nosuchprogram` | status 127 |

The log has each login, each command, each end with its status, and "6 connections served".

**Found on the way:**
- **Refusals weren't logged.** OpenSSH's client first only asks whether a key would do, and sshd logged only signed attempts. Now every refusal is logged.
- **The test's host side waited for a line from the previous run's log.** It connected before sshd listened: "Connection refused". The script now removes its log first, as http-test does.
- **Before the first build, three problems** came out of reading the code:
  - a loop that would spin while the client's window was full;
  - input that could pile up without limit;
  - the user name logged as given.

  All three are fixed above.

---

## 915 · K181's AArch64 half: a program may read the CPU's ID registers (id-regs-1)

[The entry](journal/915-id-regs-1.md)

`aarch64-test` covers both ways, as the table shows. It passed on main with every change of this branch, the step fix last. `riscv64-test` and `smp64-test` passed; the kernel host tests passed (646). `riscv64-test` and `smp64-test` show that the shared `regs` program and the x86 build are unchanged. The kernel builds for x86_64, aarch64, riscv64 and loongarch64 with no new warning.

---

## 916 · The CPU's crypto instructions on AArch64 (k181-a64-1, K181)

[The entry](journal/916-k181-a64-1.md)

- **On the host (x86_64):** `cargo test --release --features audited` in crypto passes, every test binary.
  - hardware.rs's new `isar0_is_decoded` checks the two values a program reads under QEMU, which id-regs-1's journal gives: cortex-a72's 0x11120 and max's 0x1021111110312120. It also checks each field's steps, and that the fields beside them change nothing.
  - On an AArch64 Linux host, `the_cpu_is_asked_and_the_knob_works` would compare with /proc/cpuinfo's aes, pmull, sha2 and sha512. There's no such host here.
- **On TheTaaJ: `hwcrypto`** (user/src/bin/hwcrypto.rs) compares the algorithms forced portable and on the CPU's instructions. It is the host's hardware.rs comparison, sized for QEMU's emulated CPUs. The inputs come from a seed it prints. Each algorithm runs both ways:
  - AES's three key sizes, in runs of 0-12 blocks, and back;
  - AES-GCM at every length to 99, plus 50 longer ones at random byte offsets, a quarter of them with a byte changed;
  - SHA-256, SHA-384 and SHA-512, in pieces and whole;
  - HMAC, CMAC and the key wrap;
  - plus known answers both ways: FIPS 197's AES-128 (C.1) and AES-256 (C.3, five blocks at once), and 180-2's "abc" for SHA-256 and SHA-512.
- **hwcrypto64-test and aarch64-hwcrypto-test** (kernel64/scripts/hwcrypto-test.sh): passed.

| CPU | Offered | Checks |
|---|---|---|
| x86_64 max | AES-NI, PCLMULQDQ, SHA-NI; this QEMU's max has no SHA512 | 3620, all passed |
| AArch64 cortex-a72 (the kernel decodes the `mrs`) | AES, PMULL, SHA256; SHA-512 portable | 3710, all passed |
| AArch64 max (FEAT_IDST's trap) | AES, PMULL, SHA256, SHA512 | 4310, all passed |

The script also checks what each CPU offers, since QEMU's models are fixed. A routine never runs on a CPU that lacks its instructions, and one that has them doesn't fall back to portable code unnoticed.

**Four mutations of the routines were all caught** (scratchpad k181-mutate.py), each by building and booting:
- the four-block path's last EOR on the fourth block: AES-256's known answer;
- decryption without the round key's InvMixColumns: AES-128's answer back;
- SHA-512's last double round taking its constants from the wrong register: SHA-512's known answer (on max);
- PMULL's a1·b1 in place of a1·b0: AES-GCM's comparison.

---

## 917 · Rows that say what is built: J114, J101, K262 (rows-true-5)

[The entry](journal/917-rows-true-5.md)

**Checked:** each claim against its journal (the checks repo-1 makes, the tests lldb-1 ran on each CPU). `tools/lanes-check.py`: 137 open items, every one in a lane.

---

## 918 · Growing an encrypted TaajFS volume (grow-crypt-1, J118)

[The entry](journal/918-grow-crypt-1.md)

- **taajfs host tests:** 354 unit tests pass, and so do sealed (23), slots (15) and user_keys (8). The new tests:
  - a grow whose tree is written past the old one: read back whole, scrubbed with nothing mended, checked clean;
  - a power cut at every write of a grow, both at the least size and at a bigger one. 28 writes each; every cut left the old size or the new, and no block key was used twice;
  - a grow past a node of the seal tree, so the tree gains a level;
  - a grow with no room on a device that cannot say its size: refused, nothing written;
  - copies, one seal copy, a disk with user slots (its slot block moves past the new tree), and per-user keys.
- **Mutations:** 5 of 6 were caught. The one missed is removing the ceiling during the grow's commit. No test makes an allocation past the old end inside that commit, so the ceiling stays as a guard that no test covers.
- **Coverage:** TaajFS 95.9% (floor 95).
- **tfstool** (7 and 11) and **the file service** (203) pass. tfstool's encrypted test shrinks the volume, grows it back to 3000 blocks, and checks the image length against `device_end`.
- **On TheTaaJ:** shrink64-test and aarch64-shrink-test pass. The encrypted boot now shrinks the volume 7932 -> 4096, is refused a grow to 4106, then runs `growfs /mnt`, which takes it back to 7932. High reads whole, a file written after the grow reads back, fsck is clean on the host, and nothing is on the disk in the clear. fstools64-test (a plain growfs) passes too.

---

## 919 · git over SSH, both ways (git-ssh-1, K260 with K185)

[The entry](journal/919-git-ssh-1.md)

- **`git-ssh64-test` and `aarch64-git-ssh-test`** (kernel64/scripts/git-ssh-test.sh), new; both pass.
  1. TheTaaJ's git, with TheTaaJ's ssh through `core.sshCommand`, against an OpenSSH sshd the test starts on the host (no root). It clones, makes a commit, pushes it, and fetches the commit the host's post-receive hook made.
  2. The host's git, with OpenSSH's ssh, against TheTaaJ's `sshd -n 4` running TheTaaJ's git on a bare /srv.git:
     - a push of two commits, one carrying 300 KB of random bytes (more than one window);
     - a clone, compared file by file and commit by commit;
     - `ls-remote`;
     - `archive --remote` of one file.
     sshd's log shows each command run as `git receive-pack '/srv.git'`, `git upload-pack ...` or `git upload-archive ...`.
  3. The host's `git fsck --strict` finds both repositories whole.
- **Without the libc change,** part 2's push fails as above. With it, it passes.
- **Not broken:** sshd64-test, ssh64-test, git64-test, githttp64-test (the pipe case of `forwarded`, refactored), pipe64-test (126 checks) and conformance64-test all pass.
- **`cargo test` in ssh:** 51 and the rest pass.

---

## 920 · K181's AArch64 routines in the constant-time check (k181-ct-1)

[The entry](journal/920-k181-ct-1.md)

`make crypto-ct-test` passes again: branches.py, on both CPUs now. It is a part of test64, which passed in full-1217.

---

## 921 · Ours takes over, an algorithm at a time (k180-1, K180)

[The entry](journal/921-k180-1.md)

- **crypto, host:** every test passes, `--features c,audited`. The vectors (24 tests) and the differential tests (16, with the new `chosen_takes_each_algorithm_from_its_table`) pass both ways, on the CPU's instructions and portable.
- **`make crypto-ct-test`** passes. **Coverage:** crypto 97.3% (floor 97).
- **`make crypto-timing`** at 20 s a row (above): no row of any suite above 2.7.
- **Boot tests, every one whose programs moved to `Chosen`:**
  - x86_64: tls64, ssh64, sshd64, keyring64, keyringtpm64, swap64, signcheck64 (K106's signed programs), tfscrypt64, crypt-root64, tpm64, hibernate64;
  - AArch64: aarch64-tls, aarch64-ssh, aarch64-sshd, aarch64-keyring, aarch64-swap, aarch64-tfscrypt.
  
  All pass. hibernate64 passing shows keyd on `Chosen` and hibernate on `Audited` agree, as they must: both give the same bytes. No format changed, so a disk, ring or swap sealed before this opens after it.

---

## 922 · read-retry-1: a block whose check fails is read again from the medium before its copy

[The entry](journal/922-read-retry-1.md)

- **New:** `a_block_read_wrong_once_is_read_again_from_the_medium_not_mended`. A test device gives a directory block's bytes wrong at its first read, and the volume is mounted over a cache.
  - With copies and without, the file reads right and nothing is mended.
  - The block on the disk is not written.
  - With the retry taken out, the test fails: the block is mended (1, expected 0).
- The existing mend tests (`a_damaged_metadata_block_is_read_from_its_copy_and_mended` and the scrub's) still pass: damage on the medium still goes to the copy and is mended.
- taajfs: 355 unit tests, sealed 23, slots 15, user_keys 8. fileserver: 203 + 3.
- Boot tests: diskfail64, scrub64, tfscrypt64, smallfiles64 and aarch64-tfscrypt pass (the last two after the machine slept, on 4caddb64e).

---

## 923 · alloc-runs-1: a file's data in one piece where it can be

[The entry](journal/923-alloc-runs-1.md)

- **New:**
  - `a_free_run_is_the_first_long_enough_or_the_longest_seen` (bitmap): 300 random maps against a model, across byte and page edges, plus a 2^28-block empty map;
  - `a_file_written_whole_lands_in_one_piece_past_the_holes`: written again, a big file, and `put_at` past the start; a remount reads everything back and the check is clean;
  - `a_file_that_grows_a_write_at_a_time_stays_in_few_pieces`;
  - `appends_on_a_fresh_volume_stay_in_few_pieces`: three write sizes, each with its limit;
  - `with_no_stretch_long_enough_a_file_takes_what_there_is`: written down to the reserve, then Full;
  - `the_data_allocators_rules_each_hold`: on bits set by hand, the goal first, the search from the start, a block taken in the middle never given out twice, the reserve, and the ceiling.
- **Mutations:** 8 of the rules broken on purpose, one at a time. All 8 are caught:
  - the goal first;
  - room to grow;
  - rewrites to the lowest free block;
  - the reserve;
  - a used block given out;
  - a stretch renewed;
  - the second search from the start;
  - `put` with a stretch.

  Four were caught only after `the_data_allocators_rules_each_hold` was added.
- **Results:**
  - taajfs 361 unit tests, sealed 23, slots 15, user_keys 8; fileserver 203 + 3; tfstool 11 + 7, and `make tfscheck` (crosscheck with the C tool, GPT check);
  - coverage taajfs 95.9% (floor 95).
- Boot tests, all pass: boot64, smallfiles64, fsbench64, fstools64, shrink64, snapshot64, tfscrypt64, crypt-root64, diskfail64, aarch64-test, aarch64-shrink.

---

## 924 · K212: where a start's time goes now - re-reading the program from the disk (spawn-7, measured, no code)

[The entry](journal/924-spawn-7.md)

No code changed. The measurements are boots of the main tree with `TAAJ_SPAWN_TIMES=1`. The experiment's change to `taajfs/src/cache.rs` was undone, and the ISO rebuilt before any test.

---

## 925 · K212: TaajFS's cache keeps files' data (cache-data-2)

[The entry](journal/925-cache-data-2.md)

taajfs: `cargo test` (371 + 23 + 15 + 8), coverage 95.9% (floor 95). fileserver: `cargo test` (203 + 3). Under KVM on this base: boot64, aarch64, user-keys64, crypt-root64, tfscrypt64, shrink64, aarch64-shrink, snapshot64, fs-suspend64, diskfail64, fstools64, scrub64, trimdisk64, riscv64-disk and smallfiles64. The measurements (fsbench64, smallfiles64, the start times, the big read) were made on cache-data-1.

---

## 926 · A request on a shared channel, its answer at another end, in one call (call-reply-1)

[The entry](journal/926-call-reply-1.md)

- threadcheck's `call_reply` cases (thread64-test, aarch64-thread-test), each against a send and a receive:
  - answered;
  - refused before sending in four ways (no SEND; no RECEIVE on the reply end; a bad channel; a bad reply end), with nothing left at the server and the carried handle still the caller's;
  - the peer gone (PeerClosed, not sent);
  - the queue full (QueueFull, not sent);
  - timed out (sent, the request still there for the server);
  - dropped unanswered (PeerClosed, sent);
  - an answer too big (BufferTooSmall, sent, the answer kept for a bigger buffer).
- Mutations, each caught: the RECEIVE check dropped (escape64-test: ESCAPE); "sent" written and never put back on a failed send (thread64-test).
- Kernel host tests 643 passed, 3 ignored. Builds for x86_64 (main's one warning), aarch64, riscv64, loongarch64 with none new.
- Under KVM: fuzz64, aarch64-fuzz, escape64, aarch64-escape, thread64, aarch64-thread, boot64, aarch64, riscv64, smp64, ipcparts64 and ipcbench64.

---

## 927 · Where a program start's time goes on one CPU (onecpu-1)

[The entry](journal/927-onecpu-1.md)

Measurement only; nothing changed. The batches and scripts are described above (`p24`, `n24` put on a copy of the test disk, chello and sh rebuilt from this tree).

---

## 928 · The display's copy to the screen, a row at a time (display-present-1)

[The entry](journal/928-display-present-1.md)

- `cd gfx && cargo test`: 20 passed, the new test among them. Two mutations caught (see above).
- gui64-test, aarch64-gui-test, screen64-test (the magnifier's three pictures, K127), deskbench64-test, edit64-test, aarch64-screen-test, aarch64-edit-test, boot64-test, smp64-test: all passed.
- Measured under KVM on MaK-WSL, one CPU (`SMP=1`), on onecpu-1's test disk with the new `sh` and `chello` (`p24`, `n24`).

---

## 929 · Interrupt time kept apart from threads' CPU time (irq-time-1)

[The entry](journal/929-irq-time-1.md)

- Kernel host tests: 648 passed (5 new: `irqtime`), 3 ignored.
- The four targets build (x86 with main's one warning).
- boot64-test, smp64-test, riscv64-test, loongarch64-test, aarch64-test (second run; the first's one failure above), thread64-test, aarch64-thread-test, race64-test, top64-test, kill64-test, ipcparts64-test: all passed.
- Measured under KVM on MaK-WSL, one CPU, onecpu-1's test disk with `s300` (300 lines of the same text) added.

---

## 930 · The terminal moves its drawn rows on a scroll (term-scroll-1)

[The entry](journal/930-term-scroll-1.md)

- `cd gfx && cargo test`: 21 passed (1 new). `cd console && cargo test`: 52 passed (1 new), 1 ignored.
- gui64-test, aarch64-gui-test, screen64-test, aarch64-screen-test, edit64-test, aarch64-edit-test (scrolling regions, the alternate screen), languages64-test, aarch64-languages-test (rows beyond ASCII, drawn whole), boot64-test: all passed.
- The screenshot comparison above (QEMU's `screendump`, KVM, one CPU).

---

## 931 · The firmware's framebuffer write-combining on the PC (fb-wc-1)

[The entry](journal/931-fb-wc-1.md)

- The four targets build (x86 with main's one warning).
- smp64-test (20, 2 and 1 CPUs, with K256's CPU offline and back), boot64-test, boot64-uefi-test, gui64-test, screen64-test, suspend64-test, hibernate64-test: all passed. In the 20-CPU boot the PAT line once, 19 CPUs awake, none saying its PAT differs.
- `display bench` as above. The real PC: on part B's list.

---

## 932 · The display draws a window's damage at most once a tick (display-frame-1)

[The entry](journal/932-display-frame-1.md)

- gui64-test, screen64-test, deskbench64-test, edit64-test, languages64-test, boot64-test, aarch64-gui-test, aarch64-screen-test: all passed.
- `cat v300` / `cat s300` measured, key to screen and screenshots compared, as above.
- By hand: run `cat` on a long file in the terminal, and the text scrolls as before; type, and each key appears at once.

---

## 933 · A card's video memory write-combining for its driver, named card by card (fb-wc-2)

[The entry](journal/933-fb-wc-2.md)

- mode64-test, screen64-test, boot64-test, gui64-test, deskbench64-test, aarch64-screen-test, aarch64-test: all passed. The four kernel targets build (x86 with main's one warning).
- See Tests. By hand: `mode 800x600` in the terminal on a PC with QEMU's standard VGA, and the screen is drawn right at the new size.

---

## 934 · An answered caller held for 10 us, not for one system call (sched-30)

[The entry](journal/934-sched-30.md)

Kernel host tests and the 4 targets' builds. Under KVM, ipcbench (9 pairs against `call-reply-1`, above), thread64, aarch64-thread, smp64, ipcparts64, boot64, aarch64, riscv64, race64, gui64, kill64 and top64.

---

## 935 · The fuzzer's children make their calls again (fuzz-stops-1)

[The entry](journal/935-fuzz-stops-1.md)

- `fuzz64-test` and `aarch64-fuzz-test` (seeds 1-100), and `fuzz-test.sh` by hand with seeds 101-500 (x86_64, KVM).
- Look for `fuzz: N made all their calls` with N near 100, not only for the test passing. (Since the review's commit the test itself fails below 90.)
- The review's commit (2026-12-17): `fuzz64-test` and `aarch64-fuzz-test` pass, 97 made all their calls on each; with `SLEEP_UNTIL` taken out of `WAITING`, `fuzz64-test` fails naming call 47 (SLEEP_UNTIL); abi's tests (85) pass, and fail with `LAST` set below the highest call.

---

## 936 · full-1217-fix-1: the full test's three failures, all in tests, none in a feature

[The entry](journal/936-full-1217-fix-1.md)

The fix round reruns the failed parts and their neighbours on full-1217-fix-1: watch64-test, cargo64-test, aarch64-cargo-test, aarch64-profile-test and profile64-test. Their results are in the testing notes.

---

## 937 · K252: Linux beside TheTaaJ on the same QEMU, and the x2APIC by default (sched-27)

[The entry](journal/937-sched-27.md)

- Host: the kernel's 643 tests (`cargo test --lib --target x86_64-unknown-linux-gnu`). `smp::the_x2apic_by_default_with_the_ways_back` is new, and `vtd`'s QEMU test now reads the opt-out flag. `cargo check` passes for x86_64 plain and with `--features xapic`.
- Boots (KVM, x2APIC now the default): smp64 (2, 4 and 20 CPUs), protect64, iommu64, iommu64-amd, suspend64, hibernate64, hibernate-user64, boot64, boot64-uefi, audio64, usb64. Under TCG: smp64 (the xAPIC: `qemu64` has no x2APIC).
- The measurements above: `tools/schedbench-linux/linux-guest.sh` with `TAAJ_CPU=host`, and `make schedbench64-test TAAJ_CPU=host` with `KERNEL64_FEATURES=x2apic` (then the xAPIC's plain default) and without.
- By hand: the boot log's `[apic]` line says the mode and why. `apic=xapic` in a UEFI menu entry gives `[apic] xAPIC mode: asked for (apic=xapic, or built with xapic)`.

---

## 938 · K252: a cross-CPU wake taken apart step by step, and KVM's paravirtual end of interrupt (sched-28)

[The entry](journal/938-sched-28.md)

See the list above. The PV EOI is used only under KVM. TCG and the other hypervisors take the old path unchanged, which the AArch64 and RISC-V boots and every TCG run of x86 cover. Under KVM, the hibernate and suspend tests check the two places where the word changes hands.

---

## 939 · K252: KVM's paravirtual IPI measured - no faster than the command register here (pv-ipi-1, journal only)

[The entry](journal/939-pv-ipi-1.md)

- Measurement only; the code was taken out. `wakeparts-test.sh` run by hand with `TAAJ_ACCEL=kvm TAAJ_CPU=qemu64,kvm-pv-ipi=on`, on ISOs built from `sched-28` with and without `TAAJ_PV_IPI=1`, three rounds interleaved. Every run passed its own checks.

---

## 940 · K252: a Linux guest's wake taken apart the same way - where TheTaaJ's 6-8 µs go (linux-wakeparts-1)

[The entry](journal/940-linux-wakeparts-1.md)

- `TRACE=1 sh tools/schedbench-linux/linux-guest.sh KERNEL WORK LOG 2 4`, with the host's WSL kernel (6.6.114.1, which has CONFIG_FTRACE_SYSCALLS), three times, each guest finishing and its trace taken apart (196-199 busy wakes per guest). Once without TRACE as before: unchanged. `wakeparts.py` takes 0.07 s on a guest's 10,000 lines.
- TheTaaJ's side: `wakeparts64-test` (`make`) and the three ICR runs of pv-ipi-1 on the same machine.
- No kernel or program of TheTaaJ changed.

---

## 941 · K252: a woken waiter no longer sets up a second wait to find its first one over (return-path-1)

[The entry](journal/941-return-path-1.md)

- Host: the kernel's 644 tests (`before_waiting`'s own among them). The four targets build; x86_64 has only the known `set_energy_saving` warning (it gets used on sched-29).
- Boots, all passed: kill64, smp64, thread64, times64, fuzz64, ipcbench64, schedbench64, wakeparts64, boot64, aarch64-thread, aarch64-times, aarch64-fuzz, aarch64, riscv64, loongarch64.
- **A scare, and why it was noise:** in that batch, wakeparts64's untraced `schedbench` gave 20 µs for the busy wake, and its traced whole 17.6-18.2 µs, both above the 15-18 µs before the fix. The two stamped kernels (without and with the fix) were then run through `wakeparts-test.sh` interleaved, two rounds each:

  | busy wake (2 / 4 CPUs) | without the fix | with the fix |
  |---|---|---|
  | "back in its program", traced | 1599 / 1735, 1805 / 1855 ns | 859 / 981, 1055 / 1004 ns |
  | the whole wake, traced | 14692 / 16302, 15666 / 18281 ns | 13846 / 16708, 15248 / 16458 ns |
  | schedbench, untraced | 16 / 16, 19 / 18 µs | 15 / 15, 15 / 18 µs |

  The fix is better in every pair but one (the whole, 4 CPUs, round 1, within its spread), and the 20 µs did not come again. It was one run during an hour of boots on this host, which stalls now and then (sched-5). The lesson again: single runs mislead, so interleave.
- The measurement above: an ISO with the stamps, before and after, two boots each, interleaved.

---

## 942 · K257: the saver profile packs woken threads onto awake cores (sched-29)

[The entry](journal/942-sched-29.md)

Kernel host tests: 644 passed, 3 ignored (647; one new). Builds for x86_64, aarch64, riscv64 and loongarch64 with no warning. Under KVM: `top64-test` (also under TCG), `aarch64-top-test`, `thermal64-test`, `smp64-test` and `riscv64-test` passed.

---

## 943 · K259: where a boot's time goes, measured from a disk; a quick boot without the PIT (boot-9)

[The entry](journal/943-boot-9.md)

- Host: the kernel's 644 tests. `tscrate::the_cleanest_window_has_the_smallest_edges` is new. `boot-timeline.py --self-test`.
- `quickboot64-test` passes under KVM (1.35 s to the shell; the stated rate believed) and under TCG (3.70 s; the PIT measured).
  - **Mutation:** with `calibrate(true)` forced, it fails with "a quick boot with a stated TSC rate still read the PIT".
- Regression (every self-test, so the PIT's cross-check as before): boot64, boot64-uefi, uefi-menu64, smp64, suspend64, times64, kernel64-test.
  - kernel64-test's first run failed two of tpm2's swtpm tests with "Connection reset by peer". That is the port collision TheJat-WSL fixed on `tpm2-ports-1` (mailbox 315/226), not yet on main. Run again with `RUST_TEST_THREADS=1`, every test passed.
- The measurements above: `make boot-timeline`, and with `BOOT_TIMELINE_ARGS="--boot-from virtio"` and `nvme`.

---

## 944 · K281: a disk request without mapping the client's window (memrw-1)

[The entry](journal/944-memrw-1.md)

- Host: `abi`'s 85 tests (`a_copy_is_cut_at_every_page_edge` new); the kernel builds for x86-64 and AArch64 with no new warning.
- Host: the kernel's 644 tests (`cargo test --lib`), unchanged.
- Boots, all passed on the final code (KVM for x86-64; AArch64 and RISC-V emulated): smp64 (echoc's part 10b, on every boot of it), ahci64, nvme64, diskfail64, sdhci64, virtio-modern64, trimdisk64, fstools64, fsbench64, fs-suspend64, tfscrypt64, iommu64 (the direct path, K80), usb64 (usbstorage), boot64, aarch64-test (blkcheck, echoc), riscv64-disk-test, riscv64-test (echoc).
- Measured: `QUICK=1 make smallfiles64-test SMALLFILES_LINUX=`, two runs on each side (above).

---

## 945 · K?-long-unmap measured under emulation; AArch64's walks 70 times faster (long-unmap-3)

[The entry](journal/945-long-unmap-3.md)

- Host: the kernel's 643 tests.
- The kernel builds for x86-64, AArch64, RISC-V and LoongArch with no new warning.
- Boots, all passed on the final code:
  - bigmem64 and aarch64-bigmem, each run again after `shoot-many` was added;
  - pages64, aarch64-pages, protect64, aarch64-test, smp64, riscv64-test.
- Measured: the walk-only experiment above (x86-64 TCG, one CPU, before against after); the walk's times in bigmem64 (KVM) and aarch64-bigmem (TCG).
- Mutations (AArch64): neither was caught, as explained above.

---

## 946 · One wait for a chunk's AArch64 TLB flushes (long-unmap-4)

[The entry](journal/946-long-unmap-4.md)

The AArch64 memory tests (bigmem's walk and shoot modes, the pages test) cover the changed path. As long-unmap-3 says, under TCG they show that nothing breaks, not that the flush is needed.

---

## 947 · K258: TheTaaJ on 64, 128 and 255 CPUs (scale-1, measured, no code)

[The entry](journal/947-scale-1.md)

No code changed. Boots and `schedbench64-test` with `SCHEDBENCH_CPUS="16 64 128"`, on sched-28's tree, under KVM.

---

## 948 · The volume kept across boots: `audio.volume` and `volumed` (volume-kept-1)

[The entry](journal/948-volume-kept-1.md)

- Automated: `volumekept64-test` (new); `abi`'s host tests (`a_kept_volume_is_read_back_as_written`, `anything_else_is_not_a_volume`); servicefile's 25; audio64, usbaudio64, users64, boot64 (with smp64) and aarch64-test.
- By hand: `volume 30` then `poweroff`; at the next boot `volume` says 30%. `setting set audio.volume 60` changes the sound at once.

---

## 949 · The volume keys (volume-keys-1)

[The entry](journal/949-volume-keys-1.md)

- Automated: `volumekept64-test` (its third boot); the input crate's 136 host tests (one new); usb64, gui64, aarch64-keys, aarch64-gui, boot64 and screenoff64 (the display's other keys and settings).
- By hand: press Volume Up on a keyboard that has it (or Fn plus the laptop's key). The serial log says `[display] volume key: N%` and `[volumed] the volume is N% (kept)`, and the sound changes.

---

## 950 · volumed puts the volume back after the mixer returns (volume-kept-2)

[The entry](journal/950-volume-kept-2.md)

- Automated: `volumekept64-test` (three boots; its refused value `loud` is said once); `usbaudio64-test` (the speaker's mixer).
- By reading: `volumed.rs`'s loop. The stream is pushed after the settings' waits, so an index at or past `settings_waits` is the mixer. `wanted` is only refilled from `applied` when empty.

---

## 951 · zlib's and ninja's objects rebuilt when their flags change (zlib-flags-1)

[The entry](journal/951-zlib-flags-1.md)

- Automated: ground2-64-test and aarch64-ground2-test (they link `libz.a`); the reproduction above, by hand (no test target: it needs a tree built with other flags).
- By hand: build once, run `make zlib64` again (nothing compiled), then `make zlib64 TAAJ_CFLAGS=...` with a flag changed (all 15 compiled).

---

## 952 · Tests that a slow host failed: the serial self-test, audio64, and failed logs kept (stall-tests-1)

[The entry](journal/952-stall-tests-1.md)

- Automated: audio64-test, update64-test, boot64-test (with smp64-test), and kernel64-test (with `RUST_TEST_THREADS=1`, for the tpm2 collision above).
- By hand: after a `make test64` with a failure, `ls build/test64-failed-logs` holds that part's logs, and they are still there after `make test64-again`.

---

## 953 · `ps` and `top` show the CPUs' interrupt time (irq-time-2)

[The entry](journal/953-irq-time-2.md)

- See Tests. By hand: `ps` ends with the `interrupt handlers:` line; `top -n 2` shows `interrupts:` under its first line in each frame.

---

## 954 · A hibernated session resumed only at its own user's log-in (k245-user-1)

[The entry](journal/954-k245-user-1.md)

- Automated: `hibernate-user64-test` (new, in TEST64_PARTS); `devices`' host tests (`a_users_image_names_them_and_opens_only_with_their_ring`); and, for what these changes touch, hibernate64, hibernate64-uefi, thermal64, power64, suspend64, users64, keyring64, boot64 and kernel64-test.
- By hand: on a test disk (`hibernate-test` on it), as bob, `setting set power.button hibernate` as an administrator first, then press the power button. At the next boot, log in as another user (nothing is resumed), then as bob (his session is back).

---

## 955 · next-mak-1: MaK-WSL's branches for the round after full-1217, merged onto full-1217-fix-1

[The entry](journal/955-next-mak-1.md)

- Host: abi 90 tests; the kernel's 657 (`--lib`, x86_64 Linux). The four targets: x86_64 with no warning, AArch64 and LoongArch64 clean. RISC-V needs `volumed` built first (volume-kept-2 adds it, and the RISC-V kernel embeds the programs), which `riscv64-test` does.
- Boots (MaK-WSL, KVM, under the test lock, 2026-12-17, on next-mak-1 before main was merged in): **all 35 passed, none failed** - `unsafe-check` (243s), `idl-check` (1s), `kernel64-test` (281s), `boot64-test` (677s), `aarch64-test` (154s), `riscv64-test` (148s), `loongarch64-test` (67s), `schedbench64-test` (98s), `wakeparts64-test` (32s), `smp64-test` (28s), `top64-test` (25s), `aarch64-top-test` (44s), `thermal64-test` (341s), `quickboot64-test` (7s), `riscv64-disk-test` (40s), `smallfiles64-test` (219s), `volumekept64-test` (116s), `usbaudio64-test` (20s), `ground2-64-test` (20s), `aarch64-ground2-test` (17s), `audio64-test` (60s), `update64-test` (241s), `hibernate64-test` (90s), `hibernate64-uefi-test` (100s), `hibernate-user64-test` (165s), `sysinfo64-test` (27s), `escape64-test` (14s), `kill64-test` (56s), `thread64-test` (49s), `times64-test` (99s), `fuzz64-test` (17s), `suspend64-test` (107s), `pages64-test` (15s), `aarch64-pages-test` (15s), `aarch64-keys-test` (261s).
- **full-1218** (2026-12-17): this branch with main 85e38ce33 merged in (numbering only on main's side: no code changed), then `with-mounts-1` and `merge-stop-1`. Conflicts: only `docs/who-does-what.md`, a row appended on each side, both kept (no row duplicated). marker-check, journal-check (merge-stop-1's: 21 entries, each with its testing note), testing-notes and lanes-check pass. The kernel unchanged (c648bd0 holds TheKernel's main de6d596). The full test: TheJat-WSL's, tonight (the user's decision).
- Then TheJat-WSL's `registry-quiet-1` (TheTaaJ 0e2d4b261, TheKernel 9471a29) and `rows-true-6` (45e581cc5, docs only), both ready-check clean on their side (mails 262, 263): TheKernel's merge clean (check-boot.sh, 6 lines added), TheTaaJ's only the kernel pointer (to that merge, c7a82d2). Checked after: the doc checks (23 entries, each with its testing note); the registry's 37 host tests; `taaj::MOUNTS`, which registry-quiet-1 reads, is in the merged `user/src/lib.rs`.

---

## 956 · Asking the registry's list first makes a start slower, and the refusals no longer cost (with-mounts-1, journal only)

[The entry](journal/956-with-mounts-1.md)

- Measurement only; nothing changed. `pn-run2.sh` (the scratch script: KEYS as above, `SRC=` disk) on `build/image64.iso` of `irq-time-2`, with the three disks described.

---

## 957 · A merge refuses an entry without its testing note before anything changes (merge-stop-1)

[The entry](journal/957-merge-stop-1.md)

- `sh tools/merge-item-test.sh SCRATCH`: cases A-I all as wanted. It's git only, on local bare copies, so the server isn't touched.
- The same test with main's `merge-item.py` and `journal-check.py`: H and I fail as in bug 1's evidence. That proves the cases test the fix.
- `python3 tools/journal-check.py` on main: 0 unnumbered entries, exit 0. On full-1217-fix-1's tree: the 26, exit 1. `ready-check.py` on full-1217-fix-1's tree: each of the 26 once.

---

## 958 · registry-quiet-1: the registry no longer logs every program's probes of the mounts

[The entry](journal/958-registry-quiet-1.md)

- `cd registry && cargo test`: 37 passed, including `a_probed_name_not_given_is_not_said_but_every_other_miss_is`. With `is_said` made always true, that test fails.
- The check-boot.sh check, run by hand on the old build's boot64 log: it finds 205 lines there, so it can catch them.
- boot64-test and aarch64-test: both passed, check-boot.sh's new check included. In boot64's log the misses went from 205 to 3, all three worth saying: clib's "net", and the shell's "disk" and "nosuch" (the last two are in EXPECT). AArch64's logs have none. No new warnings.

---

## 959 · Rows that say what is built: J57, K106, K109, K184, K180 (rows-true-6)

[The entry](journal/959-rows-true-6.md)

- Each claim was checked against its entries' text: J57's against entries 397-401 and 403, and against `hand_down` in libc/src/spawn.rs.
- `tools/lanes-check.py`: every open item is in one lane.
- `tools/ready-check.py`: ready.

---

## 960 · build-lock-1: one build of a port's directory at a time; full-1217's git tests never ran

[The entry](journal/960-build-lock-1.md)

- `sh -n` on the four scripts.
- Two concurrent `make git64` runs: both exit 0, with git built (4431720 bytes).
- The full test: full-1218 tonight runs every test64 part with this, the four git parts included.

---

## 961 · full-1218-fix-1: three of my test scripts fixed after full-1218's night test (browse-test, keyring guards, power-test)

[The entry](journal/961-full-1218-fix-1.md)

- Fix round on TheTaaJ 8ca3cf7dc (full-1218-mak-fix-1), with TheKernel as a local merge of full-1218-mak-fix-1 (7c70076) and this branch. Run with `make -k -j3` under the test lock. These 16 parts passed:
  - boot64, aarch64;
  - browse64, intremap64;
  - aarch64-power, aarch64-trace, trace64;
  - hibernate-user64, hibernate64, hibernate64-uefi;
  - keyring64, keyringtpm64, aarch64-keyring, crypt-root64, user-keys64.
- power64-test failed (bug 3). With the fix, power64-test and aarch64-power-test passed.
- This branch's TheKernel (4905ffd) has the same contents as the tree tested (`git diff` is empty).

---

## 962 · privacy-paths-1: no TheTaaJ program says where it was built - rustc's paths remapped, and a check

[The entry](journal/962-privacy-paths-1.md)

- After a full rebuild, 0 paths in:
  - all 375 Rust programs (x86_64 and AArch64);
  - the four kernels;
  - libc.a and libc.so;
  - a C program linked again against the new libc.a (clong: 14 before, 0 after).
- `make paths-check`: "none of 194 files says where it was built". It fails on a binary built before this branch (clong: "has 14 of this machine's paths").
- Boots: boot64-test, aarch64-test, riscv64-test and loongarch64-test passed. kernel64-test's host tests: 3796 passed, 0 failed.
- After the fix round (bug 3): `make paths-check` passes ("none of 194 files"), and paths-check on all four kernels passes. boot64, aarch64, riscv64 and loongarch64 passed again, and kernel64-test's 3796 host tests.
- paths-check is placed after aarch64-git-ssh-test, outside git's pair of tests.
- No test script matches a panic's path. Each greps "panicked at" alone (checked: every `panicked at` in the kernel's scripts, tools/ and the Makefile). tools/fuzz.sh strips the tree's path from host fuzzers' panics, which this does not touch.

---

## 963 · c-window-1: windows for C programs - taaj/window.h in libc

[The entry](journal/963-c-window-1.md)

- cwindow64-test passed: "17 checks, 0 failed". The checker found:
  - first screen: "magenta and green 200x100 at (211, 183) and (421, 183), white between";
  - second screen: "blue 424x240 at (201, 173), no magenta left".

  Both screens were also looked at by eye: the cut title with no broken character, the blocks, the grip, the new title.
- The 300 ms wait took 300 ms ("waited 300 ms for 300"; checked as at least 300 000 000 ns and under 3 s).
- boot64-test, aarch64-test and riscv64-test passed with the window module in libc (it builds for every target; clib and the C programs on each unchanged).
- Not tested in a boot: a KEY event longer than 32 bytes (typing gives one byte at a time; the split uses the same const-checked `cut`), and EACCES (the display refuses only programs it does not trust).
- The test runs on x86_64. AArch64's C programs and ramfb screen are there (gui-test boots them); the test there comes with NetSurf's window step.

---

## 964 · netsurf-1: NetSurf 3.11 on TheTaaJ - it lays out and draws a page, headless (K235, step 1)

[The entry](journal/964-netsurf-1.md)

- clib: three new checks, `strftime %s`, `strptime %s` and `strptime %s refuses` (520 in all). A mutation of each (strftime's number off by one, strptime's off by one, its overflow check removed) fails its check by name.
- `make netsurf64` from a clean directory takes about 20 s.
  - A second run compiles nothing.
  - Two clean builds give the same program: sha256 69293511be1ed3ea…, 2,969,520 bytes, a static PIE like git's.
  - The builder's user and host names are not among NetSurf's strings (bug 4's are libc's).
- netsurf64-test passed. NetSurf exits with code 0, and the screen has:
  - the orange block, solid, 200 x 100 at (8, 90), below the 30-pixel toolbar;
  - text above it (808 dark pixels) and below it (1762);
  - the page white beside it.
  The screen was also looked at by eye: the heading, the block, the paragraph with its blue underlined link, and the toolbar saying "Done".
- boot64-test passed with the libc change (`library: 520 checks, all passed`).
- **A cold build** (MaK-WSL's question, mailbox 368): with the source already downloaded, the 12 libraries and NetSurf build in 35 s from an empty directory on this machine. The first test64 on a machine also downloads the 9 MB source once, into host-tools/.
- **No network:** with no copy of the source and no network (`unshare -rn`), the build stops with curl's own line, then `build-netsurf: the download failed (no network?): put netsurf-all-3.11.tar.gz (SHA-256 …) at …/host-tools/netsurf-all-3.11.tar.gz to build without one`. It leaves no `.part` file.
- netsurf64-test sits after aarch64-git-ssh-test, outside git's pair of tests (MaK-WSL's nit).
- The cold build linked privacy-paths-1's libc.a, and holds none of the machine's paths. The binary this entry's tests used was linked before that branch, so it holds libc's Rust paths (bug 4); they go with privacy-paths-1.

---

## 965 · taajfs-read-1: a file's whole blocks read straight into the reader's buffer

[The entry](journal/965-taajfs-read-1.md)

- taajfs's 380 host tests pass, two of them new:
  - **reads_at_every_alignment_give_the_files_bytes**: a checksummed file of READ_RUN_MAX + 5 blocks and 123 bytes, read at 7 offsets × 8 lengths (1 byte to longer than a run), each compared with what was written.
  - **a_damaged_blocks_bytes_never_reach_the_reader**: a whole read, a read from inside the damaged block (through one block, then the next straight), and a read of the blocks before it.
- **Planted faults:** without the zero-fill, the damage test fails ("a byte of the damaged block reached the reader"). With the buffer's place off by one after a run, the alignment test fails ("offset 0, length 4097").
- **Host time** (a scratch benchmark, not kept: 308 KiB read 2000 times from a checksummed MemDevice): 112 us before, 103 us after. The host's malloc reuses memory, so there the zero-fill cost no page faults. On TheTaaJ it did (MaK-WSL's 75-100 us), so the gain there is larger; MaK-WSL's stamps will say how much. On the host the CRC is now most of the read: fix 2.
- **On TheTaaJ** (fsbench64-test, an 8 MiB file read into memory, PC under KVM):
  - 1 CPU: 1538 MB/s before; 2067 and 2073 after (+35%);
  - 2 CPUs: 1775 before; 2038 and 2121 after (about +17%).

  The other columns do not touch the read path, and moved both ways between the three runs: the run-to-run noise.
- Passed: boot64-test (library 517 checks, files 48, fscheck), aarch64-test, riscv64-disk-test, diskfail64-test, tfscrypt64-test, scrub64-test, fsbench64-test, bigendian-taajfs.

---

## 966 · Six items' rows made true: K238's four formats, K235's and K169's entry numbers, J99's, K251's and K108's steps (rows-2)

[The entry](journal/966-rows-2.md)

- **How the rows were found:** for each of K238, K235, K169, J99, K251, K108 and K212, every journal entry naming the item was compared with the numbers its row cites. Titles told the steps from passing mentions. K212's row was left: its entries 924-934 are MaK-WSL's, and the row is theirs to keep.
- `python3 -I tools/ready-check.py`: ready.

---

## 967 · SIGCHLD at a child's stop and continue: job control's last kernel part (k45-chld-1)

[The entry](journal/967-k45-chld-1.md)

- Host: `kernel/abi` 90 tests; the kernel's 657 (`--lib`). The kernel builds for x86_64 and AArch64 with no warning.
- **The test tests the change:** with `tell_watchers_of_job` taken out of `stop_job` and `continue_job`, `jobcheck64-test` fails. chldstop's checks 1-4 and 6 fail, its SIGCHLD count stays 0 through the stops and continues and reaches 1 only at the end; check 5 (the refused value) passes either way.
- `jobcheck64-test` and `aarch64-jobcheck-test`: passed (104 s, 103 s), jobcheck's 5 checks and chldstop's 6 each.
- Boots (KVM, under the test lock): all 11 passed - `kernel64-test` (221s), `jobs64-test` (37s), `aarch64-jobs-test` (37s), `kill64-test` (53s), `fuzz64-test` (17s), `aarch64-fuzz-test` (18s), `escape64-test` (14s), `boot64-test` (608s), `aarch64-test` (129s), `riscv64-test` (236s), `loongarch64-test` (65s).

---

## 968 · k45-libc-1: SA_NOCLDSTOP reaches the kernel - libc's half of K45's SIGCHLD at a child's stop and continue

[The entry](journal/968-k45-libc-1.md)

- clib: six new checks, through sigaction and signal only (chldstop.c, in jobcheck64-test, checks call 98 itself):
  1. a stop and a continue each send SIGCHLD;
  2. SA_NOCLDSTOP is kept and given back;
  3. with it, a stop and a continue (both seen by waitpid) send none;
  4. signal() after it turns stops back on;
  5. with it, a child's end still sends SIGCHLD;
  6. the old action comes back without the flag.
  When clib may not start programs, they are counted as skipped (6).
- Mutations, each in a boot of its own:
  - the flag forced to 0 fails check 3 alone;
  - the flag forced to 1 fails checks 1 and 4 alone.
- Boots: boot64-test (`library: 523 checks, all passed`), jobcheck64-test, aarch64-test and aarch64-jobcheck-test passed; smp64-test passed with boot64.

---

## 969 · k106-imaged-1: the image test's sh in /bin and signed (K106's last test disk)

[The entry](journal/969-k106-imaged-1.md)

- imaged64-test passed, and its log has no "sh is not signed".
- aarch64-imaged-test passed 5 of 7 runs with the change: the two failures are bug 1's hang, before any line of this change is checked. It passed 7 of 7 without it. In the passing runs the log has no "sh is not signed".
- `sh -n` and `bash -n` pass on the script.

---

## 970 · clib-chld-wait-1: sigsuspend's lost wake-up fixed; a SIGCHLD that never comes fails clib's check, rather than hanging the test

[The entry](journal/970-clib-chld-wait-1.md)

- **A planted lost SIGCHLD** (the handler left the 8th unrecorded): boot64-test failed the check with the "not seen in 2 s" line and "FAILED: a child's SIGCHLD, then waitpid WNOHANG finds it: 50 times", and went on to its end instead of hanging. That was the first round, before the sigsuspend fix; the message's wording changed since, not its logic.
- **With the fix:** boot64-test, aarch64-test and imaged64-test passed; aarch64-imaged-test passed three runs of three, with no "not seen" line.
- **No test here makes the gap happen on purpose:** it is a few instructions wide. MaK's widened-gap runs are the proof (13 of 50, then 0 of 50), and clib's guard turns any return of it into a failed check.

---

## 971 · taajfs-crc-1: TaajFS's block checksum by carry-less multiplication on x86-64 (K212, fix 2)

[The entry](journal/971-taajfs-crc-1.md)

- **Differential tests**, in `format::clmul::tests`. The fold is compared with the tables:
  - every length from 0 to 600 bytes, at every alignment 0-15;
  - 4092, 4096, 4109, 65536 and 65599 bytes;
  - a running sum carried in from four starting values (0, all ones, two others).

  The known sum of "123456789" (0xCBF43926) and `partition::crc32` are checked both ways. They pass with the default flags and with `RUSTFLAGS=-Ctarget-cpu=x86-64`, so runtime detection, not the compiler, picks the path; the fold ran (no "no PCLMULQDQ" line). 427 taajfs host tests pass (all its test binaries); clippy is clean.
- **Mutations caught:** one constant (k3) off by one bit; the Barrett step's lane selector changed; the 16-byte loop stopped early. Each failed the tests.
- **Host speed, 4 KiB blocks:** tables 3180 MB/s, fold 38251 MB/s (12 times).
- **TheTaaJ:**
  - QEMU's default CPU model has no PCLMULQDQ, so the default runs use the tables: boot64, fsbench64 passed.
  - With `TAAJ_CPU=host`, the fold: boot64, fsbench64, tfscrypt64, scrub64, diskfail64 passed.
  - Other architectures (the tables): aarch64, riscv64-disk passed; bigendian-taajfs passed (Miri as s390x: 83 tests, the tables only, in 108 minutes).
- **fsbench64, `TAAJ_CPU=host`, alone on the machine,** 8 MiB file written, read, by memory (MB/s):

| CPUs | Before | After, first run | After, second run |
|---|---|---|---|
| 1 | 285, 1628, 462 | 304, 3496, 595 | 290, 3585, 595 |
| 2 | 275, 1740, 334 | 312, 2850, 386 | 273, 2574, 359 |

  The runs alternated after, before, after, the same build otherwise (format.rs stashed for the before). A big read is about twice as fast on 1 CPU and half again on 2. The small-file times were alike in all three. An earlier after-run, made while another test had just ended, had 2-CPU small-file times three to seven times these: noise, as the alternating runs show.

  Neither run has taajfs-read-1's change, which is on its own branch. Read into memory, the two together take the copy and most of the sum out of a big read.

---

## 972 · k125-design-1: per-client channels, designed (K125's limit per program)

[The entry](journal/972-k125-design-1.md)

No code, so no tests. The note's claims about today's registry were checked against `registry/src/lib.rs` (LOOKUP answers with a copy of the registered handle) and `registry/src/table.rs` (a namespace has a label and a narrowed flag, and no parent yet).

---

## 973 · The shell gives programs their environment (shell-env-1)

[The entry](journal/973-shell-env-1.md)

- `make tools64-test`: the three lines above, on both CPUs.
- By hand: `export X=1; awk 'BEGIN { print ENVIRON["X"] }'` prints 1; `X=2 awk ...` prints 2 and leaves no X behind; `unset X` then gives an empty line.

Boots (KVM, 2026-12-18): tools64-test 405 s (`hello`, `kept`, `one | two |` on both the PC and AArch64), boot64-test 628 s, jobs64-test 31 s, gui64-test 185 s - all pass.

---

## 974 · The tick kept through short idles: no timer write in a wake-up's path (tick-keep-1)

[The entry](journal/974-tick-keep-1.md)

- Host: the kernel's 658 tests, `keep_tick_only_in_a_run_of_short_idles` among them. x86_64, AArch64 and LoongArch64 build with no warning; RISC-V through `riscv64-test`.
- Boots (KVM, under the test lock): all 17 passed - `kernel64-test` (229s), `boot64-test` (620s), `smp64-test` (29s), `wakeparts64-test` (32s), `thermal64-test` (346s), `quickboot64-test` (9s), `suspend64-test` (111s), `hibernate64-test` (92s), `kill64-test` (51s), `thread64-test` (47s), `times64-test` (98s), `top64-test` (23s), `aarch64-test` (187s), `aarch64-thread-test` (55s), `aarch64-times-test` (99s), `riscv64-test` (215s), `loongarch64-test` (61s).
- `schedbench64-test` passed in every one of the 16 interleaved boots above, and in the 3 runs with the stamps.

---

## 975 · The choice and the charge taken apart: the own queue looked at once (sched-31)

[The entry](journal/975-sched-31.md)

Host: `cargo test --lib` in `kernel/kernel64` (658 tests, 83 of them `sched`). The kernel checks for x86_64 and AArch64 with no warning.

Boots, on this machine under the test lock (TheKernel c8110d2):
- At the first commit (c8ac02ea): `smp64-test` passed in 91 s, `schedbench64-test` 98 s, `aarch64-thread-test` 136 s and `aarch64-test` 129 s. `thread64-test` failed on bug 1.
- Then `thread64-test` three times here and three times on tick-keep-1 (fdb3ab73d, TheKernel f4f91b8): all passed, K98's measure 300 ms on both.
- At bug 1's fix (408b9230): `thread64-test` three times (56, 47, 48 s) and `aarch64-thread-test` twice (119, 38 s), K98's measure 350 ms each time (349 once on AArch64). Then `smp64-test` 28 s, `schedbench64-test` 97 s and `aarch64-test` 125 s: all passed.

To measure the parts again: the stamps are in TheKernel's scratch commit 8e08a27 (`sched.rs`'s `pick_stamp`, `threads.rs`'s `ch`), not pushed. They print `[experiment] choosing, program to program, 2048 (median/90% cycles)` in `schedbench64-test`'s logs.

---

## 976 · A switch that pokes nobody reads nothing more (sched-32: K254)

[The entry](journal/976-sched-32.md)

- Boots: `smp64-test` and `thread64-test` (TLB shootdowns across CPUs), `schedbench64-test`, `aarch64-test` (its K256 self-test takes the last CPU offline through PSCI and back, so `answering` leaves a switched-off CPU out) and `aarch64-thread-test`.
- `cargo test --lib` in `kernel/kernel64`: `hotplug::tests::only_the_ones_switched_off_are_left_out` and `smp`'s iter test.

Boots, on this machine under the test lock, at TheKernel d47b827: `smp64-test` passed in 37 s, `thread64-test` 48 s, `schedbench64-test` 97 s, `aarch64-test` 132 s (its K256 CPU offline and back included) and `aarch64-thread-test` 40 s.

---

## 977 · A walk's pages forgotten once, by the shootdown (unmap-walk-1)

[The entry](journal/977-unmap-walk-1.md)

- `thread64-test` and `aarch64-thread-test` check `discarded_reads` (the line "a page given back while only read, then written, is read as written on another CPU (200 rounds)").
- An unmap of a whole mapping on x86, RISC-V and LoongArch now does no `invlpg` in its walk. A test that counted flushes, or relied on this CPU forgetting before the shootdown, would see that; none does.

Boots (KVM, 2026-12-18), TheKernel 6d3a3bf:
- thread64-test 58 s and aarch64-thread-test 117 s (and thread64 on 85cbde3, the check without the fix: failed, 200 of 200);
- memmanager64-test 73 s, protect64-test 21 s, bigmem64-test 57 s, aarch64-bigmem-test 53 s, smp64-test 30 s;
- schedbench64-test 98 s: a start's read step 156/108/174 us on 1/2/4 CPUs, 163/109/195 on sched-32, within one run's noise, so the cycle counts above are the measure;
- aarch64-test 123 s, riscv64-test 223 s, loongarch64-test 65 s.

All pass.

---

## 978 · A woken thread is not left behind a CPU that woke for another (sched-33)

[The entry](journal/978-sched-33.md)

Proven by the host test, which fails on the old code. Rounds 48 and 50 passed (schedbench64-test, 2 and 4 CPUs): no cost measured, and the race counted at 426 hand-overs in one 4-CPU run. Its wake-up gain is lost in this base's COM1 noise, so measure it again on a base with the virtio console (K280, `vconsole-2`) once both are merged. Still to do before a merge: a full test64.

---

## 979 · The log on a virtio console: the driver and the kernel's handover (vconsole-2)

[The entry](journal/979-vconsole-2.md)

Every PC boot now has a virtio console, and logd writes the log there; `TAAJ_VCONSOLE=0` gives COM1 alone, for a comparison. AArch64's boots keep the PL011 unless `TAAJ_VCONSOLE=1`. A boot whose log shows `the log service carried nothing for a second` failed (`check-boot.sh`, hibernate, suspend, power): the virtio console stalled. Still to do: a full test64 (TheJat-WSL's sixth point: smp64, gui's key repeat).

---

## 980 · The CPU's features for programs: AT_HWCAP and AT_HWCAP2 (hwcap-1)

[The entry](journal/980-hwcap-1.md)

`aarch64-test` (regs, in the user self-test) and `ground2-64-test` / `aarch64-ground2-test` check the words on the machine. A CPU with more features (`-cpu max`) only sets more bits: the checks compare with what the same program reads, not with a fixed value.

---

## 981 · USB selective suspend on the second controller too (k83-usb-two-1: K83)

[The entry](journal/981-k83-usb-two-1.md)

`usbtwo64-test` fails with "power did not send its policy to the second controller's bus" when power has no handle 5: check power.service's `grant usb2.power.tx send` and that init names `usb2.power.tx` in its table. `cargo test` in `devices` says first if a grant moved. "was not suspended" with both "sent to" lines present means usb2 did not read handle 7: check usb.service's `grant usb$n.power.rx receive` (one file of places since K76 step 2; usb2.service is gone), which must stay eighth (`devices::usb_power::BUS_HANDLE`).

---

## 982 · full-1219-fix-1: my two failures in full-1219's run (taajfs's PCLMULQDQ on a soft-float target, tcc-test's full disk)

[The entry](journal/982-full-1219-fix-1.md)

- Host: taajfs's tests, 429 passed (`cargo test --release`). The soft-float compile is as in bug 1.
- clippy 1.100.0 with `-D warnings` reports style lints (`chunks_exact_to_as_chunks`, `manual_is_multiple_of` and others) across format.rs and volume.rs, most of them older than taajfs-crc-1. The repo's gate is unsafe-check's two lints.
- Fix round on this branch (TheTaaJ 1dd1760a6, TheKernel db57767), one part at a time under the test lock, 2026-12-18 14:19-15:10 UTC. All seven passed: unsafe-check, boot64, aarch64, tcc64, aarch64-tcc, rustc64, aarch64-rustc.
  - tcc64: both clibs, the one tcc compiled from clib.c and the one /src/build linked, said "library: 503 checks, all passed". The log has no FAILED line.
  - rustc64 and aarch64-rustc: taajfs compiled on TheTaaJ for x86_64-unknown-none, 7815010 bytes, the host's rustc's byte for byte (4.71 s on x86_64, 51.79 s on AArch64).
- After the round, with change 3 (TheKernel 82cd399): usb64-test passed.
- Not rerun here: sysrq64, which is MaK-WSL's (mailbox 383; their round 70 passed it), and aarch64-imaged, which passed on the run's own retry.

---

## 983 · full-1219-fix-1, MaK-WSL's part: vconsole-2's two bugs (the dump written twice, the virtconsole in QEMU's anonymous places), and two review notes

[The entry](journal/983-full-1219-fix-1-mak.md)

The fix round of the whole fix-1 (both parts, TheTaaJ at this commit) re-runs every part full-1219's run failed: rustc64, aarch64-rustc, tcc64, aarch64-tcc, sysrq64 and usb64, plus unsafe-check, boot64 and aarch64. Results in the next commit of this branch.

The fix round's results (MaK-WSL, round 72, 2026-12-18, TheTaaJ f25643920, TheKernel 0c2b8b6, TheBootloader 1d73d9d; under KVM, each part in turn under the test lock): every part passed - unsafe-check (260 s), boot64-test (659 s), aarch64-test (143 s), sysrq64-test (43 s, the dump once), usb64-test (40 s, the hot keyboard unplugged by its name), tcc64-test (76 s), aarch64-tcc-test (158 s), rustc64-test (4826 s) and aarch64-rustc-test (2831 s). With TheJat-WSL's 229 of 234 in full-1219's run and its five failures each explained and fixed here, this is the merge's full test.

---

## 984 · A start no longer asks the registry for init each time, and taaj::start loses no handles (spawn-10)

[The entry](journal/984-spawn-10.md)

The branch is libc's and taaj's part (fd38d1580); init.rs is as on main. Passed on it or its first commit (main's kernel de6d596):
- round 58: crash64, inithang64, kill64, boot64, aarch64;
- round 59: ssh64, ipcbench64, debug64, crash64, inithang64, kill64, boot64, aarch64.

Measured on vconsole-2's base: rounds 58 and 60. Round 61 measured a yield in init, taken back.

Still to do before a merge: a full test64. The kept handle is one more in every program that has started another, and only the whole suite says whether some other check counts handles.

---

## 985 · K212: init's answer taken apart with both sides' clocks; what an IBPB costs (spawn-9, measured, no code)

[The entry](journal/985-spawn-9.md)

No code changed. To measure again:
- **init's answer:** put the two scratch commits (TheTaaJ b5d885a4, TheKernel 64fe840) on a tree with the virtio console. Run `TAAJ_CPU=host SCHEDBENCH_CPUS=N make schedbench64-test` and pair the lines' stamps: `sent at`/`answered at` in libc's line, `got at`/`replied at` in init's.
- **The IBPB timing:** TheKernel 97fa054 (scratch) says `[spec] SCRATCH round N` at boot.

---

## 986 · The object wait, unless a word has moved: for ppoll and pselect (wait-unless-1)

[The entry](journal/986-wait-unless-1.md)

Round 62 (the branch before mail 288's change, on full-1219's first head): thread64-test, aarch64-thread-test, fuzz64-test and boot64-test passed, threadcheck printing every case. Round 66, the branch as pushed (no entries allowed, on c76c33153): thread64-test, aarch64-thread-test and fuzz64-test passed (fuzz: 100 children, 95 made all their calls, 4 killed for breaking a rule, 1 stopped at 2 s); threadcheck printed its line with the no-entries case. Still to do before a merge: a full test64.

---

## 987 · ppoll-1: ppoll, pselect, poll and select wait with OBJECT_WAIT_UNLESS - no handler waited through, no EINTR without one

[The entry](journal/987-ppoll-1.md)

- clib's check with the old poll.rs and signal.c: two imaged64 boots, bugs 1 and 2 seen in both (above).
- With the fix: two imaged64 boots, both libcs "library: 524 checks, all passed", the race check silent.
- Round on this branch, one part at a time under the test lock, 2026-12-18 15:51-16:17 UTC. These passed: unsafe-check, boot64, aarch64, basics64 and aarch64-basics (ppoll's and pselect's own checks: a pending signal, one during the wait, the timeout), pipe64, aarch64-imaged, thread64, ninja64 (which waits in ppoll), ssh64, net64, cmake64, git64.
- tcc64 failed on "a 1 MiB file to map" only: the disk is full, the failure full-1219-fix-1 fixes (tcc-test's disk 48 -> 64 MiB), not in this branch's base. The race check in the clib that tcc compiled was silent.
- python64 failed before booting: CPython did not build ("use of undeclared identifier '_SC_TTY_NAME_MAX'"). That is older than this branch: libc has had ttyname_r since cmake-2, so CPython's configure, run afresh, now finds it, and libc has no _SC_TTY_NAME_MAX. It goes on a branch of its own.

---

## 988 · Interrupt time by kind: the timer, the serial port, TLB answers (irq-time-3, K282 step 3)

[The entry](journal/988-irq-time-3.md)

Round 65 (on full-1219's first head, 22a1ef3fa): loongarch64-test passed; boot64, aarch64 and riscv64 did not build, because that head itself did not (fuzz's NUMBERS 104 against LAST 100: full-1219's own break, fixed by TheJat-WSL in c76c33153), so nothing of this branch ran there. Round 66, on c76c33153: boot64-test, aarch64-test and riscv64-test passed, and the self-test's line came from every CPU checked, for example "interrupt time by kind: 28807 ns in 3 ticks, the timer's 28807 ns - the split adds up to the total". In a quiet self-test only the timer interrupts, so the whole split is the timer's. Round 73 (the reply's words, ps's and top's lines): boot64-test (check-boot requires ps's line by kind), aarch64-test, top64-test and aarch64-top-test (to come). Still to do before a merge: a full test64.

The words (c3008056e and the rebuilt TheKernel 75a9665) have not been booted yet: boot64-test (check-boot.sh now requires `ps`'s "interrupt handlers by kind: timer ..." line twice), aarch64-test, top64-test and aarch64-top-test (top's "interrupts by kind" line) are the boots they need. Host: abi 92 tests, kernel64 667; kernel64 checks clean on x86_64, AArch64 and LoongArch (RISC-V stops only at the fresh tree's missing build/c-riscv64/ctls, as always); top and shell build (clippy, release), no warning on the new lines.

---

## 989 · A program started again from an unchanged file is not read again (images-1)

[The entry](journal/989-images-1.md)

Round 75 runs the parts listed under Tests. Its results are added here before this is queued for a full test.

---

## 990 · Bridges' own `_PRT`s: the swizzle stops at a bridge that routes its own slots (k14-bridge-prt-1)

[The entry](journal/990-k14-bridge-prt-1.md)

- **aml:** 19 tests, 3 of them new:
  - `a_root_ports_own_prt_routes_what_is_behind_it`: a root port with a `_PRT`, a switch below it, a port without one, a port whose `_PRT` has INTA# only, an unnamed bridge;
  - `qemus_q35_has_no_bridge_prt`: every slot and pin as before, also behind an unnamed bridge;
  - `qemus_q35_with_the_bridge_ssdt_routes_by_the_bridge`: q35's DSDT with the SSDT; every slot 1-31 and pin by the bridge, the same GSI, trigger and polarity as the swizzle to the root.
- **abi:** 90 tests (the path's packing in `a_pci_route_round_trips`). **Kernel:** `pci::` 26 (`path_to_root` two deep, and on a loop of bridges). The kernel builds for x86_64 and AArch64 with no warning.
- **protocols:** 47 tests; `make idl-check` passes. power and init check for x86_64 (and power for AArch64) with no warning.
- Boots, all on this machine under the test lock:
  - At the first commit (5424a308e, TheKernel 01890e1): power64-test, kernel64-test, boot64-test, smp64-test and aarch64-test passed, and so did `make idl-check`. prt64-test failed there on Bug 2.
  - At its fix (601e9e447, TheKernel 287a395): prt64-test passed in 151 s, with three boots.
  - At the fourth boot (9422b3cd1, TheKernel fc5430f): prt64-test passed in 174 s. That boot is the card under seven bridges, routed by Route beside the disk routed by the bridge's `_PRT`.

---

## 991 · PCI interrupt links the firmware left unset are set, not routed to line 0 (prt-1)

[The entry](journal/991-prt-1.md)

Tonight, nothing here boots on its own path (power's host refuses the registers, and q35's links are fixed), but these boots run aml: `prt64-test` (K14's routing, all four boots), `power64-test`, `boot64-test`, `smp64-test` and `aarch64-test` (virt's `_PRT`). Host: `cd aml && cargo test` (22) and `cd devices && cargo test` (94), both passed on 2026-12-18.

---

## 992 · A configuration window: power may write one range of one PCI function's space, and nothing else (prt-2, K14)

[The entry](journal/992-prt-2.md)

Tonight, with prt-1: `prt64-test`, `power64-test`, `boot64-test`, `smp64-test`, `aarch64-test`, `kernel64-test` (the host tests). Nothing calls the new ops yet, so these show no change; the window is proved by a boot once init's and power's halves are in. Results are added here before a merge.

---

## 993 · A disk's driver told to stop flushes and shuts its disk down first (k16-1, K16)

[The entry](journal/993-k16-1.md)

Tonight: `power64-test` (the shutdown: the disk's `finish` SHUT_DOWN, then the TERM, with "the disk was shut down already" expected), `stick64-test` (a USB stick as the system disk), `usb64-test`, `nvme64-test`, `ahci64-test`, `boot64-test` and `aarch64-test` (`service stop dev`, unchanged), `stall64-test` and `kill64-test` (the watchdog's -1001 and -1000, unchanged), and the SD test if one runs here. Results are added here before a merge.

---

## 994 · stop-order-1: at a shutdown, each service is stopped before the ones whose names it uses; mnt-usb's stick written, then switched off (MaK-WSL's k16-1 ask)

[The entry](journal/994-stop-order-1.md)

- servicefile host tests: `stop_order` has 6. They cover reverse order with no uses, mnt before usbstorage, a chain stopped from its far end, a cycle with the registry still last, a service using its own name, and every service exactly once with each user first.
- The new boot passed with k16-1 and also on k16-1's base (85e38ce33): the file reaches QEMU's image either way, as explained above. That is why the flush line and the order are required. The order check failed on the old init and passes on the new one.
- The round on this branch: mntusb64, power64, aarch64-power, boot64, aarch64 and hibernate64 passed. usb64 failed once on its old expected order, then passed with the order above.

---

## 995 · The panel shows the battery: charge and source, left of the clock (battery-panel-1, K159, K17)

[The entry](journal/995-battery-panel-1.md)

Tonight, as no-regression checks (none boots with a battery, see above): `gui64-test` (the desktop's panel: task bar and clock unmoved), `boot64-uefi-test` (the display started under the framebuffer), `power64-test` (the power service and its watchers) and `kernel64-test`. With `display.service`'s `power.watch` line from TheJat-WSL, the display would also be told the source on every boot; with no battery it still shows nothing.

---

## 996 · battery-panel-uses-1: the display may ask for the power service's watch (battery-panel-1's ask)

[The entry](journal/996-battery-panel-uses-1.md)

- One part at a time under the test lock, 2026-12-18: gui64-test, power64-test and boot64-test passed.
- Each boot's registry says `[registry] display may ask for: settings.change power.watch`.
- QEMU's machines have no battery, so the panel shows none either way. The source and charge are battery-panel-1's own tests.

---

## 997 · imaged-test fails when clib fails, not only when the two libcs differ (imaged-test-2)

[The entry](journal/997-imaged-test-2.md)

Tonight, with the batch: `imaged64-test`, `aarch64-imaged-test` (both should pass with 524 checks, all passed). Results are added here before a merge.

---

## 998 · python-tty-1: sysconf(_SC_TTY_NAME_MAX) - CPython did not build since libc gained ttyname_r

[The entry](journal/998-python-tty-1.md)

- One part at a time under the test lock, 2026-12-18 16:19-16:26 UTC: python64-test, aarch64-python-test and imaged64-test passed.
- imaged64: both clibs (libc.a and libc.so) said "library: 524 checks, all passed", the new check among them.

---

## 999 · crc32x-1: TaajFS's block checksum by AArch64's CRC32 instructions (K212, fix 2's second half)

[The entry](journal/999-crc32x-1.md)

- Host: taajfs's tests, 430 passed (`cargo test --release`), the new x86-64 self-test among them (PCLMULQDQ on this host). rustc 1.100.0 compiles taajfs for x86_64-unknown-none, aarch64-unknown-none and aarch64-unknown-none-softfloat.
- **Mutation:** `crc32x::sum` made wrong for 37-byte inputs only (a whole block wrong would fail the mount first). fsbench64-test failed with `fsbench: FAILED - the block check by crc32x disagrees with the tables: 37 bytes from 0`. That also shows the AArch64 boot summed by crc32x.
- fsbench64-test passed with the change, three times. Its x86_64 boots (QEMU's default CPU, without PCLMULQDQ) said "by tables", and its AArch64 boots "by crc32x".
- The four A/B runs are above. A crc32x-off run fails fsbench64-test, as it must ("crc32x" is required on AArch64).
- unsafe-check, aarch64-test and boot64-test passed on this branch.
