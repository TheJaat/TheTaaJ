# Ctrl+Alt+SysRq: the kernel's state on the serial line (debug-1: K222; K224 asked of TheJat-WSL)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-09. The user's day of development ("no night test, develop everything today"): Track C's third branch. K222 and K224 are among the "debugging on the real PC" items added that day (docs/items/era-15.md on `spawn-1`).*

## Why

- **K222:** on a real PC with no debugger attached, a machine that looks frozen - the desktop still, keys doing nothing - told nothing about why. Was a CPU spinning in the kernel, a driver stuck, a service waiting for an answer that never comes? Linux answers with SysRq (`l`: every CPU's backtrace, `t`: every task). TheTaaJ had only the crash report, for a kernel that knows it failed.
- **K224:** the crash record lives in memory (entry 164) and a power cycle loses it.

## What changed

**The key: Ctrl+Alt+SysRq**, in the PS/2 keyboard's driver (`user/src/bin/kbd.rs`):
- SysRq is scancode 0x54, which a keyboard sends for Print Screen while Alt is held (QEMU's `sysrq` key sends it always). With Ctrl and Alt held, `kbd` asks the kernel at once - as soon as the key is decoded, before it is sent anywhere. A display or window manager that has stopped does not stand in the way: the keys go from `kbd` to the display, and this one never leaves `kbd`. Neither its press nor its release is passed on.
- Not taken by anything else: the display keeps Ctrl+Alt+Delete, Ctrl+Alt+S and Ctrl+Alt+L, and Alt with Tab, F4, F7-F10 (entry 229); F11 and F12 are `kbd`'s own test bugs.

**KERNEL_DUMP (73)**, for the holder of an interrupt line's handle - a device's driver, which `kbd` is. Any program could otherwise fill the log; a driver is trusted with its device already. 73: `sched-7`'s calls are 70 and 71, `power-1`'s 72.

**The kernel's dump** (`kernel64/src/dump.rs`):
- **Every CPU's state:** the other CPUs are sent a non-maskable interrupt (x86; `nmi_others`, as a panic stops them): a CPU spinning with its interrupts off still answers. In the NMI each CPU only writes down where it was - instruction pointer, stack pointer, the ring it was in, and up to 16 return addresses walked by the kernel's own frame walker (`kernel64::symbols::walk`, over its own stack only) - into its slot. No lock is taken there (it may have been stopped holding any, the console's too), and GS is not used (it may be a program's): the CPU finds its number by its APIC's ID.
- The asking CPU writes its own slot, waits for the others (about 50 million spins at most), then prints each: `[dump] CPU 2: in the kernel at 0x...  sched::...+0x40, stack 0x..., running thread 31 "main" of shell (process 12)`, with the backtrace named by the kernel's symbols; a CPU in a program is given by its address alone (its stack is not the kernel's to walk); one that did not answer is said not to have.
- **Every thread's state:** `threads::report_all` copies the table (waiting only so long for its lock: a frozen machine may be frozen holding it), lets the lock go, then prints each thread with its program and state - running on CPU n, ready, sleeping until a time (ms after boot), blocked, ended.
- To the serial line and the log ring's kernel side (`kprintln`), so it is in `/var/log/system.log` after too.
- One at a time: a second request while one runs is refused (QueueFull).

**AArch64:** the call works and dumps the asking CPU and every thread, but the other CPUs are not asked - AArch64 has no NMI; the GIC's pseudo-NMIs (interrupt priorities) are a project of their own - and each is said not to have been asked. Its keyboard is virtio's (`hid`), which does not yet look for the key; nor does `usbhid`.

**K224 is not done.** The crash record written to a UEFI variable at a panic belongs in the panic path, `lastwords.rs`, and the next boot's record would reach the log through `logring.rs` and the log service - TheJat-WSL's files this week (Era 22). The kernel also has no UEFI runtime services mapped (the loader would hand their table over in the boot info). Asked in the mailbox (MaK-WSL 5): who does the `lastwords`/log half, and when.

## How I checked it

- **Builds:** the x86_64 kernel and ISO, the AArch64 kernel, the user programs.
- **`sysrq64-test`** (new, `scripts/sysrq-test.sh`, in `make test64`), passed: `4 CPUs and 29 threads reported; the system went on`. CPU 0 (asking) in `ipc::kernel_dump` from `syscall_entry`; CPUs 1-3 in `threads::idle_loop`, from `smp::ap_main`. 4 CPUs under KVM; Ctrl+Alt+SysRq typed once; checked - `kbd` took it; one dump, for 4 CPUs; each CPU reported and none "did not answer"; the asking CPU's backtrace in the dump; the threads listed, `kbd`'s running on a CPU (it is the one asking), the shell's and the idle threads; `[dump] done`; no panic; and a line typed after it still runs.

## Bugs

None found in the system. One in this branch's own first version, found by its test:

1. **A sleeper's time was printed as ticks.** Evidence: the first `sysrq64-test` run listed `thread 258 "user" of init (process 44): sleeping until tick 7690000000` at tick 684 - a sleep of over two years. Cause: `sched::State::Sleeping` holds the time in nanoseconds of uptime (`now_ns`), not ticks; the dump labelled it as ticks. Fix: printed as milliseconds after boot (`sleeping until 7690 ms after boot`). Proof: the kernel built again; the test's checks do not read that line, so its pass stands (the line is now right by construction: ns / 1,000,000).

## What is still missing

- **AArch64's other CPUs** (pseudo-NMIs through the GIC) and the key on virtio's and USB keyboards (`hid`, `usbhid`).
- **A blocked thread's backtrace:** only running CPUs' stacks are walked; a sleeping thread's would need its saved frame pointer read off its stack - next, with care.
- **K224** - see above.
- **The rest of SysRq** (sync the disks, reboot, kill a program): the dump only, as asked.

## Testing note

`sysrq64-test`: 4 CPUs, Ctrl+Alt+SysRq on the PS/2 keyboard; every CPU must answer the dump's NMI and be reported, the threads listed (`kbd`'s running, the shell's, the idle threads), and the system must go on (`== end ==` after it). Under KVM and TCG alike: the NMI does not depend on timing, only the wait for the answers (about 50 million spins) does.
