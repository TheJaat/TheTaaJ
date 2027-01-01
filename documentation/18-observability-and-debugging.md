# 18. Observability and debugging

This chapter is about seeing inside a running TheTaaJ: what the kernel says when it stops, what it leaves for the next boot, what a crashing program leaves behind, the system log, the tools that count and sample what the CPUs do (`top`, `trace`, `profile`), the two debuggers (one for programs, one for the kernel itself), `ps`, `/proc`, and the benchmarks used as measuring instruments. It leans on several earlier chapters. Read [03-x86_64-cpu](03-x86_64-cpu.md) first for exceptions, interrupt frames and the `int3` instruction; [05-threads-and-scheduling](05-threads-and-scheduling.md) for threads, switches and CPU time; [06-processes-and-system-calls](06-processes-and-system-calls.md) for processes, handles and system calls; [07-ipc-and-capabilities](07-ipc-and-capabilities.md) for rights on handles and memory objects; and [08-services-and-supervision](08-services-and-supervision.md) for `init`, `keeper` and the watchdog. How all of this is tested is in [19-testing-and-workflow](19-testing-and-workflow.md).

## A map of the chapter

Everything below is one of a few kinds of evidence, each with a place where it lives and someone who reads it:

```
                    when it is made                 where it goes                  who reads it
 ------------------------------------------------------------------------------------------------------
 kernel panic /     the moment the kernel stops     serial line + red screen       a person, now
 CPU exception                                      + crash record (memory)        the next boot -> log
 program fault      the moment a program breaks     the log ring (REPORT record)   logd -> /var/log/crashes
                    a rule
 debug log          all the time                    serial line + log ring         logd -> /var/log/system.log
                                                    (+ UDP, with netdebug=)        (tools/netdebug.py)
 trace events       while `trace`/`profile` record  one ring per CPU (memory)      trace, profile
 process counters   all the time (kernel counts)    PROCESS_LIST system call       ps, top, /proc
 a stopped program  when `debug` asks               the kernel's debug state       debug
 a stopped kernel   at boot, or a breakpoint        COM2 or the kernel's card,     gdb on another machine
                                                    gdb's protocol
```

Two ideas run through all of it:

1. **Get ready while healthy.** Anything that must work at the moment of failure is prepared before the failure and needs nothing at that moment: no lock, no allocation, no other program.
2. **Shared memory, one writer, a reader that checks.** The log, the traces and the crash record are all regions of memory with a fixed layout, written by the kernel without waiting for anyone, and read by a program that checks what it read is whole.

---

## 1. A panic that says where

### The idea

A **kernel panic** is the kernel deciding it cannot go on: some fact it relies on is false (an assertion failed, a value that "cannot" be missing is missing). In Rust this is the `panic!` macro, or anything that calls it (`unwrap` on `None`, an index out of range, an overflow in a debug build). A **CPU exception** is the processor itself refusing an instruction: a page fault (an address with no mapping, or not allowed), a general protection fault, a double fault (a fault while handling a fault). Chapter [03](03-x86_64-cpu.md) covers how the CPU delivers these through the interrupt descriptor table.

Either way the useful report has three parts: **what** went wrong (the message or the exception's name), **where** (the instruction address, and the source line if known), and **how it got there** - the chain of function calls that led to that point. That chain is a **backtrace** (also called a stack trace).

To build a backtrace, the code needs to know, for each active function, where its caller will resume. That return address is on the stack, but the stack is just memory: something has to say where each function's piece of it (its **stack frame**) starts. There are two common ways:

- **Frame pointers.** Every function, on entry, pushes its caller's frame pointer and makes a register (on x86_64 `rbp`, on AArch64 `x29`) point at that saved value. The saved value sits right below the return address. So from any frame you can read "the caller's frame" and "where the caller resumes", and follow the chain up. It costs a couple of instructions per function call and one register.
- **Unwind tables** (DWARF CFI, the `.eh_frame` section). The compiler writes tables that describe, for every instruction address, how to find the caller's frame. No register is spent, but reading the tables needs an interpreter for them: a fair amount of code.

A backtrace of raw addresses (`0xffffffff80132463`) still needs translating to function names. That translation needs a **symbol table**: a sorted list of (start address, function name). Given an address, you find the last function that starts at or below it; the difference is the **offset** into that function.

### An analogy

A backtrace is like finding your way out of a building by following signs that each say "you came from room X". Every room you entered, you put a sign on the door pointing back. To get out, you read the sign in the current room, go there, read its sign, and so on. The symbol table is the building's floor plan that turns "room 0x...463" into "the threads self-test, kitchen". The analogy breaks in one place that matters here: in a real building, walking to a room that does not exist just means a wall. In a kernel, reading an address that is not mapped is itself a fault - and a fault while reporting a fault can kill the report.

### How TheTaaJ does it

**Frame pointers, for both CPUs.** The kernel's `.cargo/config.toml` passes `-C force-frame-pointers=yes`. Journal entry 122 checked that the kernel's code did not grow past its page for it. The record each function makes looks like this:

```text
 higher addresses    [ caller's frame ... ]
                     [ return address     ]  <- frame + 8
 rbp / x29  ------>  [ caller's rbp / x29 ]  <- frame
                     [ this function's locals ... ]
```

**The panic handler.** In a `no_std` Rust program (one without the standard library, as a kernel must be) you write the function that runs on a panic yourself, and mark it with the `#[panic_handler]` attribute. Its return type `-> !` ("never") means the function never returns: the compiler checks that every path ends in something that does not return either.

`kernel/kernel64/src/main.rs:1176-1201`
```rust
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    arch::stop_other_cpus();
    // SAFETY: halting right after; whoever held the console never resumes.
    unsafe { console::break_lock() };
    kprintln!();
    kprintln!("*** KERNEL PANIC: {info}");
    backtrace::report(None, None, arch::frame_pointer());
    // With gdb attached (K198): stopped for it, here, to look around.
    #[cfg(all(target_arch = "x86_64", feature = "gdb-stub"))]
    if arch::gdb::attached() {
        kprintln!("[gdb] the kernel panicked: stopped for gdb");
        // SAFETY: a breakpoint: the exception handler takes it to gdb.
        unsafe { core::arch::asm!("int3") };
    }
    // The crash-record test (K188): the machine is reset, so that the
    // next boot - in the same memory - finds these last words.
    #[cfg(all(target_arch = "x86_64", feature = "fault-panic"))]
    {
        kprintln!("[test] resetting, for the next boot to find the crash record");
        // SAFETY: the PC's reset control register (0xCF9, "full reset");
        // nothing runs after it.
        unsafe { core::arch::asm!("out dx, al", in("dx") 0xCF9u16, in("al") 0x06u8, options(nomem, nostack)) };
    }
    arch::halt_forever()
}
```

The order matters. First the other CPUs are stopped (so nothing changes under the report). Then `break_lock` frees the console lock even if someone held it when the panic struck - otherwise printing would wait for a lock nobody will ever release. Then the message (`{info}` formats as "panicked at FILE:LINE:COL:" and the message), then the backtrace. The `#[cfg(...)]` lines are **conditional compilation**: the block exists only in kernels built for that CPU with that Cargo feature. A normal build has neither the gdb stop nor the reset.

**The CPU exception handler** (`kernel/kernel64/src/arch/x86_64/idt.rs:563-590`) ends the same way: stop the other CPUs, break the console lock, print `*** CPU EXCEPTION N: NAME`, the CPU's APIC id (read from the hardware, since a fault can strike where the GS register is not the kernel's), "kernel stack overflow" if the fault hit a guard page, the page-fault details, a register dump, and then `backtrace::report(Some(frame.rip), None, frame.rbp)` - except after a stack overflow, since the frame pointer is on the stack that ran out. Here the walk starts from the *faulting* code's `rbp` (saved in the interrupt frame), and the first line of the backtrace is `rip` itself - the faulting instruction. On AArch64 the call is `backtrace::report(Some(frame.elr), Some(frame.x[30]), frame.x[29])`: the faulting address, the link register `x30`, and the frame pointer `x29`.

**The walk.** The walk itself is a small, pure function in the kernel's library, so it can be tested on the host with made-up memory:

`kernel/kernel64/src/symbols.rs:40-56`
```rust
pub fn walk(frame: u64, max: usize, read: impl Fn(u64) -> u64, may_follow: impl Fn(u64, u64) -> bool, mut each: impl FnMut(u64)) {
    if frame % 8 != 0 || !may_follow(frame, frame) {
        return;
    }
    let mut at = frame;
    for _ in 0..max {
        let (caller, returns_to) = (read(at), read(at + 8));
        if returns_to == 0 {
            return;
        }
        each(returns_to);
        if caller <= at || caller % 8 != 0 || !may_follow(at, caller) {
            return;
        }
        at = caller;
    }
}
```

A Rust note: `impl Fn(u64) -> u64` means "any function or closure that takes a `u64` and returns one". The kernel passes closures (anonymous functions written `|address| ...`) for reading memory and for deciding whether a record may be read. That is what makes the function testable: the host test passes a closure that reads from a `BTreeMap`, the kernel passes one that reads real memory. `FnMut` is a closure that may change what it captures (here, a counter of lines printed).

Three rules keep the walk from faulting or looping:

- a record is read only where `may_follow` says so. In the kernel that is `mm::may_read_stack`: the same thread's 64 KiB stack slot, above its guard page, or the kernel image's data (the boot stack);
- a caller's frame must be **above** its callee's (`caller <= at` ends the walk), so a corrupted link cannot make it go round in circles;
- at most `max` frames (32).

**The kernel's own symbol table.** The names come from a table inside the kernel image. The trick is that the table's contents depend on where every function is, and where every function is depends on how big the table is. Entry 122 breaks the circle by giving the table a fixed size: the kernel reserves a 64 KiB block in its read-only data, marked with a magic number, and after linking a script fills it in place.

`kernel/kernel64/src/backtrace.rs:30-40`
```rust
/// The table, or None in a kernel whose block was never filled in.
fn table() -> Option<Table<'static>> {
    // The compiler knows what TAAJ_SYMBOLS was compiled as - zeros after
    // the magic - and would read the table as empty. `black_box` hides
    // where the pointer comes from, so the bytes are read from memory:
    // the ones the fill script wrote.
    let at = core::hint::black_box(&raw const TAAJ_SYMBOLS).cast::<u8>();
    // SAFETY: BLOCK_SIZE bytes of the kernel's read-only data, mapped for
    // as long as the kernel runs.
    Table::parse(unsafe { core::slice::from_raw_parts(at, BLOCK_SIZE) })
}
```

`TAAJ_SYMBOLS` is a `static` the compiler built as "magic, then zeros". An optimizing compiler is allowed to assume a `static` that is never written holds what it was compiled with, and could fold every read of it to "empty table". `core::hint::black_box` is an identity function the optimizer must treat as opaque: after it, the compiler no longer knows where the pointer came from, so it really reads the bytes in memory - the ones `fill-symbols.py` wrote into the file after linking.

The script (`kernel/kernel64/scripts/fill-symbols.py`) lists the functions with `nm -C` (which **demangles** Rust's encoded symbol names into readable ones), drops generic arguments (`quicksort`, not `quicksort::<u64, ...>`; 35 KB of names instead of 51), finds the block by its symbol name, works out its offset in the file from the ELF program headers, checks the magic, and writes a count, the sorted addresses and the names. Every place a kernel is built runs it.

The lookup (`Table::lookup` in `kernel/abi/src/symbols.rs:76-89`) is a binary search for the last function that starts at or below the address, returning its name and the offset; an address below the first function gives `None`. One more detail from `backtrace::report`: a return address points just *after* the call instruction. If a call is the last instruction of a function, the address after it already belongs to the next function. So the name is looked up one byte back, inside the caller.

The table lives in `abi::symbols` (a crate shared by the kernel and programs) since the profiler (section 7) needs to read it too.

What a page fault in a fault-test kernel prints, from journal entry 122:

```text
*** CPU EXCEPTION 14: page fault
    ...
    in thread "boot" (1)
    backtrace:
    #0  0xffffffff80121ac4  kernel64::run_fault_test+0x34
    #1  0xffffffff8012180e  kernel64::kernel_main+0x7ce
    #2  0xffffffff8010000e  __kernel_start+0xe
```

**Limits, as the journal states them.** Frames inside `core` and `alloc` are precompiled without frame pointers, so a call through them is skipped. After a kernel stack overflow, x86_64 does not walk at all. And a panic on a machine with more CPUs than the kernel uses (`MAX_CPUS`, 16) used to triple-fault, because the "stop the others" NMI went to every CPU including firmware-parked ones in real mode. Entry 119 found that by breaking a rule on purpose on a 20-CPU boot; the NMI now goes to each started CPU by its APIC id, and the fault test `page-20` keeps it fixed.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How to find callers | Frame pointers (`-C force-frame-pointers=yes`) | Unwind tables (DWARF CFI): an unwinder in the kernel, reading tables during a panic, is one more thing that can fault (entry 122) |
| Where names come from | A table in the kernel, filled after linking | Addresses only, looked up on the host: real hardware has only a screen, and the build that made the kernel may be gone (entry 122) |
| How the table gets in | A fixed 64 KiB block filled in place | Linking twice with a generated table: the fixed size means nothing moves and there is one link (entry 122) |
| Names | Generic arguments dropped | Full names: 51 KB instead of 35, and the function is what tells you where (entry 122) |
| What may be read | Only the walk's own stack slot or the kernel image | Following any link: a panic must not fault (entry 122) |
| On AArch64 | `lr` (x30) printed too | Frame records only: a function that calls nothing never saves its return address in a record (entry 122) |
| Stopping other CPUs | An NMI to each started CPU | The "everyone but me" broadcast: it reached CPUs parked by the firmware, which triple-faulted (entry 119) |

### See it work

On the host, from the root of TheTaaJ (each fault kernel is built with its own feature and booted in QEMU; entry 159 measured all twelve fault and e1000 parts at about a minute side by side):

```
make fault64-test
```

Each case prints a line such as `fault-page: ok (kernel read at 0x4000000000: page not present)`, and the backtrace in `build/fault64-page.log` names `kernel64::kernel_main` (the test requires it in frames 0 to 3). One case alone:

```
make fault64-page-test
make fault64-page-20-test
```

The second boots the same fault with 20 CPUs and must print the same report (entry 119). Every kernel build (`make kernel64`, for one) runs `fill-symbols.py` on the linked kernel and prints `  SYMBOLS N functions`: how many names the table holds (642 at entry 122; more now).

### Read more

- [122 A panic that says where](../docs/journal/122-backtrace.md)
- [119 Rules 1 and 3 of threads.rs, tested](../docs/journal/119-thread-rules.md)

---

## 2. Last words: the kernel says why it stopped

### The idea

Some failures cannot be recovered from: the kernel itself is broken, or the one process that restarts everything else has died. A design that stops at once on such a failure, instead of limping on, is called **fail-stop**. Fail-stop is only useful if the stop is *explained*: a frozen machine with no message is the worst outcome.

Two problems come with explaining a stop:

- **Where to say it.** A kernel's messages often go to a serial port. On a real PC, nobody is reading the serial port. The screen belongs to a display program, which may itself be dead.
- **With what.** At the moment of failure, any lock may be held forever (by the code that died), memory allocation may be broken, the page tables may be the problem. Code that runs then must need none of that.

The general answer is to **prepare while healthy**: do the risky setup (mapping the framebuffer, choosing colours) early, and keep the code that runs at the end to plain stores through pointers made ready long before.

The second idea in this section is the **essential process**. In a microkernel the system's services are ordinary processes. One of them holds the authority to start the others again. If that one dies, nothing can restart anything, and the services, seeing their channels close, exit one by one - correctly, each of them. Unix's answer is the famous "Kernel panic - not syncing: Attempted to kill init!".

### An analogy

Emergency exit signs in a building are printed and lit before any fire, and run on their own battery. During the fire nobody has to find paper, a pen or a power socket. TheTaaJ's last-words screen is the same: mapped and coloured at boot, used only at the end. The analogy stops being accurate in one way: an exit sign cannot fail because of the fire. The last-words code can - if the fault is in the page tables that map the framebuffer, drawing may fault inside a fault handler. Entry 25 says so plainly, and that the likely worst case is a second report on the serial port.

### How TheTaaJ does it

**The essential process.** When the kernel starts its first process it marks it essential. Today that process is `keeper`, which starts `init` and starts it again if it fails (K147, entry 299). Entry 25's original design marked `init` itself; the fault test still uses a kernel where the first process is `hello`, named "init":

`kernel/kernel64/src/main.rs:1046-1055`
```rust
    // In the fault-init test, "init" is a program that says hello and
    // ends, started as the first process - to see what the kernel does
    // when that one ends.
    let (first, _) = if cfg!(feature = "fault-init") {
        process::spawn("init", programs::HELLO, handles)
    } else {
        process::spawn("keeper", programs::KEEPER, handles)
    }
    .expect("starting the first process");
    process::set_essential(&first);
```

Every way a process can end - exit, fault, kill - goes through one function, `end_current`. It checks the essential process there, so no ending can miss it:

`kernel/kernel64/src/process.rs:1630-1634`
```rust
        if process.ending.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok() {
            kprintln!("[process] {} {:?} {how}", process.pid, process.name);
            if process.pid == ESSENTIAL.load(Ordering::Acquire) {
                stop_the_system(&process.name, how);
            }
```

`compare_exchange(false, true, ...)` is an atomic "if it is `false`, make it `true`, and tell me whether I was the one who did". Only the first thread of a process to end does the ending work.

`stop_the_system` (`process.rs:1694-1705`) stops the other CPUs, breaks the console lock, prints `*** THE SYSTEM HAS STOPPED: {name} {how}` with a few lines explaining that nothing can be started again, ends with `Restart the machine.`, and halts. Its `how` is a `core::fmt::Arguments`: a pre-formatted message (what `format_args!` makes) that can be printed without allocating memory.

**One writer, many destinations.** Every kernel message goes through one function, the console's `write_str`. Implementing the standard `Write` trait (a **trait** is Rust's name for an interface: a set of methods a type promises to have) is all it takes to get `{}` formatting for free. The last words were added there, so every existing message - panic, exception, register dump - reaches the new places without being written twice:

`kernel/kernel64/src/console.rs:133-152`
```rust
impl Write for Console {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        if !text.is_empty() {
            self.ended = Some(text.ends_with('\n'));
        }
        crate::arch::console_write(text);
        // And in the system log (K136) - not while stopping: last words
        // must not wait for anything.
        if !STOPPING.load(Ordering::Relaxed) {
            crate::logtap::piece(Writer::Kernel, text.as_bytes());
        } else {
            // Last words: into the crash record the next boot finds (K188).
            crate::logtap::last_words(text.as_bytes());
        }
        // And on the screen - once the kernel has taken it, to stop.
        #[cfg(target_arch = "x86_64")]
        crate::lastwords::echo(text);
        Ok(())
    }
}
```

So each piece of kernel text goes to the serial port, and then either into the system log's ring (section 4) or, once the kernel is stopping, into the crash record (section 3), and onto the red screen. The switch between "running" and "stopping" is one flag, `STOPPING`, set by `break_lock` (`console.rs:339-358`), which every fatal path already calls. It spins up to 2,000,000 times for the lock to come free (another CPU may be just finishing a line), then forces it open if it is still held (the holder may be this very CPU, faulted mid-print), sets `STOPPING`, and on x86_64 calls `lastwords::begin`. The function is `pub unsafe fn`: calling it is `unsafe` because breaking a lock is only sound if its holder never runs again. Its `# Safety` comment says exactly that, and every caller writes a `// SAFETY:` comment saying why it holds (chapter [19](19-testing-and-workflow.md) shows how `make unsafe-check` enforces this).

**The red screen.** `lastwords.rs` is the only drawing code in the kernel. `prepare` runs at boot, maps the framebuffer (which needs the page tables and their lock) and stores the two colours already converted to the screen's pixel format. At the end, `begin` (`lastwords.rs:79-92`) paints every pixel with the paper colour and writes the heading `TheTaaJ has stopped. What the kernel said last:`; from then on `echo` draws each piece of text. Every value it needs is in an atomic `static` (a global the CPUs can read without a lock). `prepare` stores `BASE` last, with `Release` ordering, and `begin` reads it with `Acquire`: if `BASE` is non-zero, everything stored before it is visible too. That ordering pair is the standard way to "publish" data between CPUs. The font is the display's own (the `console` crate), so the kernel gained no glyphs of its own. The screen is a flat dark red so that nobody mistakes it for the running system, and so the test can check its corners. Today the red screen is x86_64 only (the `#[cfg]` above); AArch64's last words go to its serial line and the crash record.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| When the essential process ends | Stop the system, with the reason | Start a new one: it would need the devices the kernel handed out once at boot, which closed with it; a second user-space boot is real design, not a patch (entry 25) |
| Where the check is | In `end_current`, the one function every ending goes through | At each exit path: one could be missed (entry 25) |
| Where last words appear | The same console writer, with the screen as one more destination | A second copy of each message for the screen: two texts to keep in step (entry 25) |
| When the screen is mapped | At boot (`prepare`) | At the stop: mapping needs page tables and their lock, which may be broken or held then (entry 25) |
| The screen's look | Flat dark red, edge to edge | The display's blue: a person must see at once that this is not the system running, and the test needs something unambiguous (entry 25) |

### See it work

On the host (each is its own kernel build and QEMU boot; the fault tests check a screenshot with `check-last-words.py`: the four corners and the bottom edge red, at least 300 sampled pixels of light text):

```
make fault64-init-test
```

prints `fault-init: ok (THE SYSTEM HAS STOPPED: init exited with code 42)`. The screenshot is left as `build/fault64-init.log.ppm` (any image viewer that reads `.ppm` opens it): a dark red screen headed `TheTaaJ has stopped. What the kernel said last:`. In normal use the red screen should never appear; if it does, it is a real kernel failure, and it says what.

### Read more

- [025 Last Words: the Kernel Says Why It Stopped](../docs/journal/025-last-words.md)
- [299 services-4](../docs/journal/299-services-4.md) (keeper, the process that is essential today)

---

## 3. The crash record: last words found by the next boot

### The idea

Last words on a screen are lost when the machine is reset, and the serial line is lost if nobody was reading. The system log (section 4) cannot help: it is written by a program, through the file service, through a disk driver, and nothing runs any more.

What a **warm reset** (a reboot without cutting power) usually leaves alone is RAM. So a kernel can write its last words into a fixed area of memory that it never hands out, and the next boot, before touching that memory, can look there. Linux does this with `pstore`/`ramoops`. Two things make it work:

- **The same place every boot.** The area's address must be computed the same way from the same machine description, without needing anything from the previous boot.
- **A self-checking format.** After a power cycle, or after firmware used that memory during the next boot, the bytes there are garbage. A **magic number** (a fixed constant that marks the start) plus a **checksum** (a number computed from the contents; if it does not match, the contents are not what was written) tells a real record from noise. The checksum here is **FNV-1a**, a simple non-cryptographic hash: for each byte, XOR it in and multiply by a prime.

A third property comes from the moment of writing: the kernel may stop at any point (a second fault, a CPU that never comes back). The record should be **whole at every moment**, so a partial write is still found and read as far as it got.

### An analogy

An aircraft's flight recorder: a box that keeps writing as long as the plane flies, built so whatever was written before the crash survives it, and read afterwards by someone else. The difference is that a flight recorder is armoured and survives anything; the crash record survives only a warm reset, and firmware may write over it before the next kernel runs.

### How TheTaaJ does it

The format is pure bookkeeping on a byte slice in `kernel64::crashrecord` (the kernel's library, so the host tests can run it):

```text
 offset  size  what
   0      8    MAGIC "TAAJCRSH"
   8      4    the text's length
  12      4    FNV-1a checksum of the text
  16      8    when the kernel began to stop (ns since 1970, 0 if unknown)
  24     ...   the text
```

Appending keeps the record whole at every moment by updating the checksum before the length:

`kernel/kernel64/src/crashrecord.rs:94-111`
```rust
pub fn append(area: &mut [u8], text: &[u8]) {
    if area.len() < HEADER || u64_at(area, 0) != MAGIC {
        return;
    }
    let length = u32_at(area, 8) as usize;
    let room = area.len().saturating_sub(HEADER + length);
    let text = &text[..text.len().min(room)];
    if text.is_empty() {
        return;
    }
    let at = HEADER + length;
    area[at..at + text.len()].copy_from_slice(text);
    let hash = fnv(u32_at(area, 12), text);
    // The checksum first, then the length: a record cut between the two
    // does not add up, and is not taken for a whole one.
    area[12..16].copy_from_slice(&hash.to_le_bytes());
    area[8..12].copy_from_slice(&((length + text.len()) as u32).to_le_bytes());
}
```

If the kernel stops after writing the new checksum but before the new length, the old length no longer matches the checksum, and the reader treats the record as not one. If it stops before the checksum, the old length and old checksum still agree, and the reader gets everything up to the previous piece. When the area is full, the rest is dropped: the first words (what stopped it, where) say the most.

Reading checks all three marks:

`kernel/kernel64/src/crashrecord.rs:65-72`
```rust
pub fn read(area: &[u8]) -> Option<(u64, &[u8])> {
    if area.len() < HEADER || u64_at(area, 0) != MAGIC {
        return None;
    }
    let length = u32_at(area, 8) as usize;
    let text = area.get(HEADER..HEADER.checked_add(length)?)?;
    (fnv(OFFSET_BASIS, text) == u32_at(area, 12)).then_some((u64_at(area, 16), text))
}
```

`area.get(range)` returns `None` instead of panicking when the range is out of bounds - a length read from untrusted memory is never trusted to index with. `.then_some(x)` turns a `bool` into `Some(x)` or `None`.

**Where the area is.** `crashrecord::place` picks the top 64 KiB of the highest usable memory region below 4 GiB on a PC (on AArch64, of memory), page aligned, below everything in use: below 1 MiB, the ramdisk, the boot info and its map, the screen, the kernel, unusable regions, and on AArch64 the device tree and its reserved ranges. Given the same machine, it is the same place every boot. `main.rs` then adds the area as one more *reserved* region before memory management starts, so the frame allocator never hands it out.

**Writing at the stop** needs no lock, because a lock may never be released at that moment. `console.rs` calls this instead of the log ring once `STOPPING` is set:

`kernel/kernel64/src/logtap.rs:163-171`
```rust
/// What the kernel says while it stops (console.rs calls this instead
/// of `piece` then): into the crash record. No locks.
pub fn last_words(bytes: &[u8]) {
    let Some(area) = crash_area() else { return };
    if !CRASH_BEGUN.swap(true, Ordering::Relaxed) {
        crashrecord::begin(area, now());
    }
    crashrecord::append(area, bytes);
}
```

`let Some(area) = ... else { return };` is Rust's **let-else**: if the pattern does not match (there is no area), run the `else` block, which must leave the function.

**Reading at the next boot** happens as early as the log ring exists, before the self-tests (`logtap::last_boot`, lines 71-91 of `kernel/kernel64/src/logtap.rs`): if `crashrecord::read` finds a whole record, the kernel prints its first non-empty line in `[kernel] the boot before this one stopped: "..."`, and the record goes into the log ring as a record of kind `CRASH`. `logd` turns those into lines whose writer is `crash`, each at level `crit`, with the time the *first* kernel began to stop. Then the area is cleared, so the same words are not reported twice.

```
  boot 1                                   (warm reset)       boot 2
  ------                                                       ------
  panic! --> console --> serial                                logtap::start
                     --> red screen                              read area: magic? checksum?
                     --> crash area  ---- RAM survives ---->      yes: ring.put(CRASH ...)
                         (begin, append...)                            "[kernel] the boot before..."
                                                                 clear area
                                                               logd: lines "crash  crit  ..."
                                                               `log -s crash`
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where to keep last words | Memory that a warm reset leaves alone, at a fixed place | A disk: the kernel has no disk driver of its own, and must not gain one for this (entry 164) |
| Format | Magic, length, FNV-1a checksum, time | No check: memory firmware wrote over, or that held something else, would be shown as a record (entry 164) |
| Write order | Checksum, then length | Length first: a record cut in between would look whole and be wrong (inferred from the comment in `append`) |
| Where in memory | Top 64 KiB of the highest usable region, below everything in use | Only "usable" memory: the first version could land on what some AArch64 boards' firmware keeps, or on a ramdisk at the top (entry 164's bug) |
| How the allocator avoids it | One more reserved region, before memory management starts | A change in `mm.rs`: unnecessary, as the region that is not usable already wins where regions overlap (entry 164) |

What it cannot do, from entry 164: a power cycle clears memory; UEFI firmware allocates from the top of memory during the next boot, so under UEFI the record may be written over (the checksum makes it ignored, never shown wrong); and nothing resets the machine after a panic except the test feature.

### See it work

On the host (two boots in one QEMU, about a minute):

```
make crash64-test
```

ends `crash64-test passed`. The test kernel is built with the `fault-panic` feature: the first boot panics on purpose and resets through port `0xCF9`; QEMU is told to reset instead of quitting (`-action reboot=reset`) so the memory stays. In `build/crash64.log` the second boot says:

```
[kernel] the boot before this one stopped: "*** KERNEL PANIC: panicked at ..." - its last words (N bytes) are in the system log (log -s crash)
```

and then, typed by the test at TheTaaJ's shell after `[logd] the last boot's last words are in the system log`:

```
log -s crash
```

shows lines like these (from entry 164):

```
2026-11-28 07:07:19.877 crash      crit  *** KERNEL PANIC: panicked at src/main.rs:950:9:
2026-11-28 07:07:19.877 crash      crit  a deliberate panic, for the crash record (fault-panic)
2026-11-28 07:07:19.877 crash      crit      in thread "boot" (1)
2026-11-28 07:07:19.877 crash      crit      backtrace:
```

### Read more

- [164 The crash record](../docs/journal/164-crash-record.md)
- [326 What the night of 2026-12-04 taught](../docs/journal/326-test-lessons-2.md) (logd closing the crash record's last line, so the test can wait for it)

---

## 4. The system log: the kernel's ring, logd, and `log`

### The idea

A **log** is a time-ordered record of what a system said. A good system log answers three questions for every line: **when**, **who** wrote it, and **how bad** it is (its **level**, or severity). Unix's syslog has eight levels; TheTaaJ uses four: `info`, `warn`, `error`, `crit`.

Getting text from a kernel into a file on disk raises a design problem. The kernel cannot wait for a disk (it has no disk driver, and its messages are written from places that must not block). So the usual answer is a **ring buffer** (also called a circular buffer): a fixed-size region where the writer keeps writing, wrapping around to the start when it reaches the end, and a reader that follows behind. If the reader falls too far behind, the writer overwrites what has not been read. That is a deliberate trade: the kernel never waits, and the log may lose data - but then it must *say* it lost data, rather than pretend to be complete.

When the writer and the reader are in different address spaces (the kernel and a program) and on different CPUs, they share memory without a lock between them. That needs a careful protocol: the reader copies a record, then checks whether the writer overwrote it during the copy; a **torn** read (half old, half new) is thrown away.

A second problem: programs print in pieces. A program prints `argc `, then `1`, then a newline, and another program's text lands in between. A log of lines must put each writer's pieces back together.

### An analogy

A conveyor-belt sushi bar. The chef (the kernel) keeps putting plates on the belt and never waits for anyone. The customer (`logd`) takes plates as they pass. If the customer is slow and the belt comes all the way round, the chef has to clear old plates to make room - and the customer notices a gap in the plate numbers and writes down "some plates went by uneaten". Where it stops being accurate: a sushi customer can see a plate while the chef is still putting it down and simply wait; `logd` cannot see the chef, so it checks after copying whether the plate it copied was replaced meanwhile.

### How TheTaaJ does it

The pipeline, from entry 163:

```
kernel's messages ─┐
                   ├─> console.rs ──> serial line (as before)
programs' output ──┘        │
                            └─> logtap.rs ──> the ring (256 KiB, abi::log) ──> init ──> logd ──> fs ──> /var/log/system.log
                                                                                                                 ↑
                                                                                                           `log` reads it
```

**The ring** (`kernel/abi/src/log.rs`, shared by the kernel and `logd`) is 64 contiguous pages (256 KiB) with a header and records:

```text
 header (64 bytes):  MAGIC "TAAJLOG1" | ring size | written | first
 record:             length u16 | kind u8 | name length u8 | pid u32 | time u64 | name | text

 places count bytes since the start and never wrap; the byte for place p is ring[p % size]

   first                                   written
     |                                        |
     v                                        v
  ...[rec][rec][rec][rec][rec][rec][rec][rec] .....  (wraps around the ring)
     ^ oldest whole record                    ^ where the next record goes
```

A record's **kind** says who wrote it: `KERNEL`, `PROGRAM` (with its pid), `STARTED` (a program's name, so later records can be named), `CRASH` (the last boot's words, section 3), `REPORT` (a program's crash report, section 5).

The writer's one rule (`put_one`, `kernel/abi/src/log.rs:178-197`) is: move `first` past every record the new one will overwrite *before* writing, and move `written` on *after*, both with `Release` ordering. The reader's side mirrors it: it checks `first` before reading (if it is behind, it reports `Lost`), copies, and checks `first` again:

`kernel/abi/src/log.rs:235-257`
```rust
    pub fn next(&mut self) -> Next<'_> {
        let first = self.ring.first();
        if self.at < first {
            let lost = first - self.at;
            self.at = first;
            return Next::Lost(lost);
        }
        if self.at >= self.ring.written() {
            return Next::Empty;
        }
        let start = self.at;
        let length = self.ring.length_at(start) as usize;
        let damaged = !(RECORD_HEADER..=RECORD_MAX).contains(&length);
        if !damaged {
            self.ring.get_bytes(start, &mut self.copy[..length]);
        }
        // Written over while it was being copied? Then the copy may be
        // half old, half new - and its length may have been too.
        let first = self.ring.first();
        if first > start {
            self.at = first;
            return Next::Lost(first - start);
        }
        // ...
```

`Next` is an **enum** with three variants - `Record(...)`, `Lost(u64)`, `Empty` - and the caller must handle each one in a `match`. That is how Rust makes "some data was lost" impossible to ignore: there is no way to get a record out without the compiler making you decide what to do with a loss.

A Rust note on the `unsafe` here: the ring lives in shared memory, so it is reached through a raw pointer (`*mut u8`), and every byte is read and written `volatile` (the compiler may not merge or skip the access). The type declares itself `Send` and `Sync` (safe to move and share between threads) with an `unsafe impl` and a `// SAFETY:` comment explaining that every access is atomic or volatile and torn records are found by the reader.

**The kernel's side** (`logtap.rs`) makes the ring as early as there is memory, before the self-tests, so the log has what came before any service. It keeps its own reference to the memory forever (`core::mem::forget(memory.clone())` - a reference that is never dropped, so the pages are never freed), and offers the memory to `init` as `log`, with only `READ` (and the rights to copy and pass it on): only the kernel writes. The boot log says `[kernel] system log: 256 KiB ring, handed to init`.

**`logd`** (`user/src/bin/logd.rs`) maps the ring, follows it with a `Reader`, and gives each piece to the `syslog` crate's `Lines`, which keeps one open line per writer and returns each line once it ends. A line left open for 2 s (a prompt) is written as it is. A `Lost` becomes a `warn` line of its own: `N bytes of the log are missing here: the ring filled before logd read it`.

The level is read from the text, because programs do not say one yet:

`syslog/src/lib.rs:57-76`
```rust
/// What the system's own messages say when something went wrong, from
/// the worst down. Matched without regard to case.
const CRIT: &[&str] = &["kernel panic", "cpu exception", "the system has stopped", "panicked at"];
const ERROR: &[&str] = &["fail", "could not", "cannot", "giving up", "error", "would not"];
const WARN: &[&str] = &["restarting", "missing", "not answered", "has not answered", "dropped", "warning", "lost", "did not", "no driver"];

/// The level of a line, read from its text.
pub fn level(text: &str) -> Level {
    let lower = text.to_ascii_lowercase();
    let any = |words: &[&str]| words.iter().any(|word| lower.contains(word));
    if any(CRIT) {
        Level::Crit
    } else if any(ERROR) {
        Level::Error
    } else if any(WARN) {
        Level::Warn
    } else {
        Level::Info
    }
}
```

`Level` derives `PartialOrd, Ord` in the order `Info, Warn, Error, Crit`, so `log -l warn` can simply keep lines whose level is `>= Warn`.

**When `logd` writes.** It reads the ring every 5 ticks (a twentieth of a second at 100 ticks a second), but writes to the disk only once the log has been quiet for 0.3 s, or the oldest waiting line is 2 s old. The reason is in the constant's comment: every request to the file service opens a channel for its answer, and the boot tests count channels with `ps` before and after the programs they run (section 9). Writing at once, `logd` would be mid-write exactly when `ps` counts. The file is appended to (`keep`, `logd.rs:212-230`); past 1 MiB it is renamed to `system.log.1` (the older copy removed first) and a new one begun, and if an append fails the directories are made and the append tried once more - on a new disk `/var/log` is not there yet. At each start `logd` writes `--- the system started ---`, so boots can be told apart. `init` stops `logd` before `fs` at power-off, so its last writes reach the disk.

**The `log` command** reads `system.log.1` and `system.log` as one text, parses each line back (`syslog::parse`), and filters (lines 72-85 of `user/src/bin/log.rs`): `-l LEVEL` keeps lines at that level or worse, `-s WRITER` one writer's lines, `-n N` the last N (20 by default), `-a` all of them, and `-b` ("since the last start") works by throwing away everything chosen so far each time `logd`'s start line is met. The file's line format, from the `syslog` crate:

```text
2026-11-28 12:34:56.789 kernel     info  [kernel] idle
2026-11-28 12:34:57.012 ahci       error [ahci] the controller would not start: no disk is attached
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How kernel and service share the log | A ring in memory, one writer, one reader, neither waits | A system call to fetch log text: the kernel would have to keep it somewhere anyway; and the serial line must never wait (entry 163) |
| When the ring is full | Overwrite, and tell the reader how many bytes it lost | Make the writer wait: the kernel writes from places that must not block (entry 163) |
| What a record holds | A piece as the writer gave it, with who and when | Whole lines from the kernel: the kernel would have to buffer each writer's open line; `logd` does it instead (entry 163) |
| Levels | Read from the text by `logd` | Levels from programs: noted for later, once programs say one (entry 163) |
| Where the file is | `/var/log/system.log` | `/log`: the test disk already had the `log` program there (entry 163's "found on the way") |
| When the ring is made | Before the self-tests | In `start_init`: the self-tests' lines were on the serial line but not in the log (entry 163) |

### See it work

On the host, two boots of one machine on one disk (`make log64-test`, x86_64; `make aarch64-log-test`, the same script on AArch64). The test waits for `[logd] the system log is on the disk: /var/log/system.log` and then types, at TheTaaJ's shell:

```
log -s hello
log -s kernel -n 2
ls /var/log/crashes
log -s peek -n 20
cat /var/log/crashes/latest
poweroff
```

and on the second boot:

```
log -a -s logd
log -b -s logd
log -a -s hello
```

Its checks (from `kernel/kernel64/scripts/log-test.sh`): `[kernel] system log: 256 KiB ring, handed to init`; exactly two `hello` lines of the form `DATE hello      info  [hello] hello from user mode!` on the first boot (the self-test runs `hello` twice, before `init` and `logd` start - proof that the ring keeps what came before the log service); `[init] stopped logd` at power-off; on the second boot three `--- the system started ---` lines in all (two from `-a`, one from `-b`) and four hellos.

By hand at TheTaaJ's shell (from `docs/using-taaj.md` and entry 163): `log` shows the last 20 lines; `log -l warn` after pressing F12 (which crashes the keyboard driver) shows `init ... kbd ended ... - restarting it` as `warn`; `log -s kernel -n 5` the kernel's last five lines.

### Read more

- [163 The system log: the kernel's ring, logd, and a log command](../docs/journal/163-log-service.md)
- [179 Channels counted while the log is being written](../docs/journal/179-ps-log-write.md)

---

## 5. A crash report per program

### The idea

When a *program* breaks a rule (reads memory it was not given, runs data, divides by zero) and has no handler for the signal that fault maps to, the kernel ends it. The rest of the system goes on: that is the point of running programs in separate address spaces. But "page fault at 0x400015" says little. Whoever debugs it first asks: what was it doing, what were its registers, what did its memory look like, and what did it print just before?

That bundle is a **crash report** (on other systems: a core dump, which is the whole memory image; or a minidump, a small selection). The useful selection is: what happened in words, every register, the top of the stack, the memory map, and the program's last output.

Without frame pointers in the program there is no chain to walk. A common heuristic is a **stack scan**: look at the words near the top of the stack and keep those that point into the program's code. Return addresses are such words, so they are likely among them - but so may be function pointers or leftover data. An honest report says "likely".

### An analogy

A traffic police report after a collision: the time and place, the car's state (registers), the skid marks leading up to it (stack words), the road map (memory map), and what witnesses heard the driver say just before (last lines printed). The skid marks are the "likely return addresses": usually they tell you the path, but not every mark on the road came from this car.

### How TheTaaJ does it

The kernel gathers, at the fault, just before ending the program (`kernel/kernel64/src/arch/x86_64/idt.rs:543-560`). It turns the page-fault error code's bits (chapter [03](03-x86_64-cpu.md)) into words - bit 4 an instruction fetch ("running"), bit 1 a write, bit 0 "not allowed" rather than "nothing there" - builds a list of (name, value) pairs for every register, and calls `process::report_current(&what, &registers, rsp)` and then `kill_current`. On AArch64 the same call gets `pc`, `sp`, `spsr` and `x0` to `x30`.

`process::report_current` adds up to 512 bytes from the top of the stack (copied with `copy_from_user`, inside the stack only) and the memory map: the program's loadable ELF segments with their permissions, its stack, and its mappings. The pure formatting is in `kernel64::crashreport`, tested on the host. The stack scan:

`kernel/kernel64/src/crashreport.rs:42-54`
```rust
/// The words in `stack` (read at the stack pointer) that point into
/// `code`: their offset from the stack pointer, and their value.
pub fn code_words(stack: &[u8], code: &[Range<u64>]) -> Vec<(u64, u64)> {
    stack
        .chunks_exact(8)
        .enumerate()
        .filter_map(|(n, word)| {
            let value = u64::from_le_bytes(word.try_into().ok()?);
            code.iter().any(|range| range.contains(&value)).then_some(((n * 8) as u64, value))
        })
        .take(WORDS_MAX)
        .collect()
}
```

This is an **iterator chain**, a very common Rust style: `chunks_exact(8)` cuts the bytes into 8-byte words, `enumerate()` numbers them, `filter_map` keeps only some and transforms them, `take(12)` stops after twelve, and `collect()` builds the `Vec`. Nothing runs until `collect` asks for items.

The report goes into the log ring as a `REPORT` record with the pid (`logtap::report`). `logd` writes the program's unfinished line first, then the report a line at a time under the program's name, at level `error` (a program broke a rule; the system went on - `crit` is reserved for the system stopping). It has always seen every line every program printed, so it keeps each program's last 10 lines (for up to 64 programs) and adds them to a file of its own in `/var/log/crashes/`, named by time, program and pid, and also as `/var/log/crashes/latest`.

One bug worth knowing about (entry 325): a ring record holds at most 1024 bytes of text (`TEXT_MAX`), and a longer text is written as several records. AArch64's report, with 31 registers, is longer; `logd` took each piece for a whole report, so every AArch64 report file held only its second half. `logd` now puts the pieces together (`syslog::ReportPieces`): any other record ends a report, but an empty ring does not (the reader may be between two pieces); a quiet while does.

What it looks like, from entry 165:

```
2026-11-28 07:44:45.127 peek       error crash report: peek (pid 2)
2026-11-28 07:44:45.127 peek       error broke a rule: page fault at 0x400015, reading 0xffffffff80100000: not allowed
2026-11-28 07:44:45.127 peek       error registers:
2026-11-28 07:44:45.127 peek       error     rip 0x0000000000400015    rsp 0x00007ffffffeffd0    rbp 0x0000000000000000 rflags 0x0000000000010202
...
2026-11-28 07:44:45.127 peek       error stack at 0x7ffffffeffd0: words that point into its code (likely return addresses, newest first):
2026-11-28 07:44:45.127 peek       error    sp+0x18   0x400058
2026-11-28 07:44:45.127 peek       error memory:
2026-11-28 07:44:45.127 peek       error    0x000000400000-0x000000402000 r-x its program
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| A backtrace for programs | Stack words that point into the code, labelled "likely" | Frame pointers in programs: it would change every program's code, and Era 9 compares compiler output byte for byte (entry 165) |
| Who keeps the report | The log service, told through the ring it already reads (a new record kind) | A new channel or service: the ring was already there (entry 165) |
| Level | `error` | `crit`: reserved for the system stopping (entry 165) |
| Last lines | `logd` keeps each program's last 10 | The kernel keeping them: `logd` already sees every line (entry 165) |
| Long reports | Pieces put back together by `logd` | Bigger records: a fixed `TEXT_MAX` keeps the ring simple; the reader does the joining (entry 325) |

Still missing (entry 165): names for program addresses (programs are built stripped, `strip = true` in `user/Cargo.toml`), and a report for a program a signal ends rather than a CPU fault.

### See it work

The kernel's self-tests make `peek`, `cli`, `port`, `memro` and `gs` break rules on purpose at every boot, and ask `echod` to crash, so a boot leaves reports to read. At TheTaaJ's shell (from entry 165):

```
ls /var/log/crashes
log -s peek
cat /var/log/crashes/latest
```

shows a report per program the self-test made break a rule; `peek`'s report as `error` lines (what it did, registers, stack, memory); and the newest report with the last lines its program printed, under `the last lines it printed (N):`. Automated on the host: `make log64-test` and `make aarch64-log-test` check these lines (section 4).

### Read more

- [165 A crash report per program](../docs/journal/165-crash-report.md)
- [325 Tier 1 on both CPUs](../docs/journal/325-arch-3.md) (the report split in two on AArch64)

---

## 6. `top` and CPU time

### The idea

**CPU time** is how long a process's threads actually ran on a CPU, as opposed to **wall-clock time**, which also counts waiting. The kernel can count it by noting, at every switch and every timer tick, how long the thread that was running ran, and adding it to its process. Chapter [05](05-threads-and-scheduling.md) covers how TheTaaJ counts it (K21, entry 114).

A tool like `top` shows **CPU usage**, which is a *rate*: CPU time used during an interval, divided by the interval's length. To get it you need two samples: read every process's CPU time, wait, read again, and divide the difference by the elapsed time. That is why `top`'s first frame always comes one interval after it starts. The convention here (as in Linux's `top`) is "percent of one CPU", so a process keeping two CPUs busy shows 200%.

### An analogy

A taxi meter shows the total fare (CPU time); to know how fast the fare is going up right now (CPU%), you look at it twice, a minute apart, and divide. The analogy breaks only in that a taxi has one meter; a process with several threads on several CPUs runs several meters at once, which is how it can show more than 100%.

### How TheTaaJ does it

`top` asks the kernel for the process list through the `system` handle - a capability that lets a program look at the system without being able to touch it (the same handle `ps` uses). The shell gives it that name: `top` is in `SYSTEM_PROGRAMS`. Each `abi::ProcessEntry` carries what `top` shows:

`kernel/abi/src/lib.rs:5855-5885`
```rust
pub struct ProcessEntry {
    pub pid: u64,
    /// The name, padded with zeros.
    pub name: [u8; 16],
    /// None while it runs.
    pub exit_code: Option<i64>,
    /// The CPU time its threads have used, in nanoseconds (as
    /// clock::PROCESS_CPU); for an ended process, all it ever used.
    pub cpu_ns: u64,
    /// The memory charged to it, in bytes: its program's pages, its
    /// stack, what it reserved and touched, the memory objects it made
    /// (its account, TheTaaJ K141).
    pub memory: u64,
    /// Its threads that have not ended.
    pub threads: u64,
    /// The handles it holds.
    pub handles: u64,
}
```

Entry 167 grew it from 5 words to 8 (`memory`, `threads`, `handles`), filled by the kernel's `PROCESS_LIST` from the process's memory account, its thread list and its handle table. No system call was added.

The rate, in tenths of a percent so it can be printed with one decimal without floating point:

`user/src/bin/top.rs:58-72`
```rust
    let mut then = taaj::monotonic_ns();
    let mut shown = 0;
    while times.is_none_or(|n| shown < n) {
        taaj::sleep(seconds * 100);
        let Some((now_entries, total)) = sample(system) else { return 1 };
        let now = taaj::monotonic_ns();
        let elapsed = now.saturating_sub(then).max(1);
        // CPU in tenths of a percent of one CPU, over the interval.
        let mut rows: Vec<(u64, ProcessEntry)> = now_entries
            .iter()
            .map(|entry| {
                let earlier = before.iter().find(|b| b.pid == entry.pid).map_or(0, |b| b.cpu_ns);
                (entry.cpu_ns.saturating_sub(earlier).saturating_mul(1000) / elapsed, *entry)
            })
            .collect();
```

`saturating_sub` and `saturating_mul` stop at 0 and at the maximum instead of overflowing - a process that is new since the last sample has no earlier value, and `map_or(0, ...)` gives it 0. The `.max(1)` keeps the division from dividing by zero. The rows are then sorted busiest first, then biggest. Each frame starts with a form feed (`\x0c`), which clears the console as `clear` does. `-n TIMES` shows that many frames and ends; `-d SECONDS` sets the interval.

A frame, from entry 167:

```
top: 15 processes, 18 threads, 39 channels; memory 24 MiB used of 511; 2 CPUs
  PID  NAME            CPU%      CPU TIME    MEMORY  THREADS  HANDLES
   48  forever        99.6%       1.485 s      32 KiB        1        3
   43  e1000           0.2%       0.006 s      32 KiB        1        5
   37  display         0.0%       0.012 s    5640 KiB        1        7
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the numbers come from | The existing `PROCESS_LIST`, its entry grown to 8 words | A new system call: none needed (entry 167) |
| What MEMORY means | What the process's account is charged | Resident pages: the account is what its memory limit counts (entry 167) |
| Which handle | `system`, which can only look | A handle with more rights: `top` must not be able to change anything (entry 167) |
| Ended processes | Left out (`ps` shows them) | Shown: they use no CPU (entry 167) |

Limits from entry 167: `taaj::process_list` reads at most 32 processes at a time (the kernel takes up to 256); no key to change the sort while it runs.

### See it work

At TheTaaJ's shell (from entry 167):

```
forever spin &
top
```

shows `forever` first, near 100%; Ctrl+C ends `top`. `top -n 1 -d 2` shows one frame, its CPU% over two seconds.

On the host, `make top64-test` (and `make aarch64-top-test`) boots two CPUs and types `forever spin &`, `top -n 2`, `top -x`. It checks two frames (`  PID  NAME` twice), `forever` first in both above 80% (it showed 99.6% in entry 167), and that `top -x` prints its usage line `usage: top [-n TIMES] [-d SECONDS]`. On AArch64's serial port the clear-screen is an escape sequence, not a form feed, which the first check missed (entry 325).

### Read more

- [167 top](../docs/journal/167-top.md)

---

## 7. Tracing: what the kernel does on every CPU

### The idea

**Tracing** records *events* as they happen - "a system call began", "a thread switched", "an interrupt came" - each with a timestamp, the CPU, and who was running. Where a counter says "how many", a trace says "what happened, in what order". Linux's `ftrace` and `perf`, and DTrace, are well-known tracing systems.

The hard requirements:

- **Cheap when off.** Trace points sit on the hottest paths (every system call, every switch). When nobody is tracing, a trace point must cost almost nothing - ideally one memory load and a branch.
- **No locks.** A trace point may run inside an interrupt handler, or in the middle of switching threads. Taking a lock there can deadlock.
- **Per-CPU buffers.** If every CPU writes to its own ring, CPUs never contend with each other.

Inside one CPU there is still a subtlety: an interrupt can arrive in the middle of writing an event, and the interrupt handler writes an event of its own. With an atomic counter (an increment that cannot be interrupted halfway), each takes a different slot number. But the interrupt's event (number n+1) may be finished *before* event n. The reader must cope with slots finished out of order.

The trick that lets a reader detect a half-written slot without a lock is a **sequence number written last**: a slot's sequence is set to 0 first, then the data is written, then the sequence is set to the event's number + 1. A reader reads the sequence, copies the data, and reads the sequence again; if both reads give the expected number, the copy is whole. This is the idea behind a **seqlock**.

### An analogy

Each CPU keeps its own diary with numbered pages. Before writing on a page, it rubs out the page number at the top; it writes the entry; then it writes the page number back. Someone reading the diaries over its shoulder copies a page only if the page number is the one expected both before and after copying. Where it stops being accurate: a person writes one diary entry at a time; a CPU can be interrupted halfway through an entry and start the next page before finishing the current one.

### How TheTaaJ does it

**The memory** (`kernel/abi/src/trace.rs`) is a header and a block per CPU; each block has its `written` count and a ring of 32-byte events (4096 per CPU):

```text
 header:   MAGIC "TAAJTRC1" | CPUs | events per ring | on (the holder writes it)
 per CPU:  written | padding | event[0] event[1] ... event[4095]
 event:    sequence (number+1, written last) | time | kind,cpu,pid | value
```

Seven kinds of event: `syscall` (value: its number), `send` and `receive` (the message's length), `switch` (the process switched *to*; the event's own process is the one leaving), `fault` (a program's page fault: the address), `interrupt` (the vector, or the GIC's id), and `sample` (section 8).

**The handle is the memory.** The kernel makes the rings once the CPUs are running and offers them to `init` as `trace`, with read and write rights. Holding that memory *is* the permission to trace: whoever holds it can switch tracing on (one word in the header) and read. No new system call was needed. `init` registers the name `trace`, which only the shell's namespace has, and the shell gives it to `trace` and `profile` (`TRACE_PROGRAMS`).

**A trace point:**

`kernel/kernel64/src/tracing.rs:27-44`
```rust
/// A trace point: `kind` (abi::trace::kind) happened, with `value`.
#[inline]
pub fn point(kind: u16, value: u64) {
    let trace = TRACE.load(Ordering::Acquire);
    if trace.is_null() {
        return;
    }
    // SAFETY: made once by `offer`, never freed.
    let trace = unsafe { &*trace };
    if !trace.on() {
        return;
    }
    let cpu = crate::arch::cpu();
    let Some(next) = NEXT.get(cpu) else { return };
    let number = next.fetch_add(1, Ordering::Relaxed);
    let pid = crate::threads::current_process().map_or(0, |p| p.pid as u32);
    trace.put(cpu, number, crate::clock::monotonic(), kind, pid, value);
}
```

`#[inline]` asks the compiler to copy the function's body into each caller, so the "off" case is truly just a load and a branch at each trace point. `fetch_add` is the atomic increment that gives an interrupted event and its interrupter different numbers. The six points in the kernel are a line each: `syscall::dispatch`, channel send and receive (after the channel's locks are released), the switch in `threads`, `process::fault_in`, and the interrupt dispatch on each architecture.

**Writing a slot**, sequence last:

`kernel/abi/src/trace.rs:243-258`
```rust
    /// Writes event `number` of `cpu` (the kernel's: each number once,
    /// from its own counter). Does nothing for a CPU past the last.
    pub fn put(&self, cpu: usize, number: u64, time: u64, kind: u16, pid: u32, value: u64) {
        if cpu >= self.cpus {
            return;
        }
        let at = self.slot(cpu, number);
        let sequence = self.word(at);
        sequence.store(0, Ordering::Relaxed);
        core::sync::atomic::fence(Ordering::Release);
        self.word(at + 8).store(time, Ordering::Relaxed);
        self.word(at + 16).store(u64::from(kind) | u64::from(cpu as u16) << 16 | u64::from(pid) << 32, Ordering::Relaxed);
        self.word(at + 24).store(value, Ordering::Relaxed);
        sequence.store(number + 1, Ordering::Release);
        self.word(self.block(cpu)).fetch_max(number + 1, Ordering::Release);
    }
```

`fetch_max` moves `written` up to `number + 1` only if that is larger: an event finished out of order does not move it backwards.

**Reading**, and a bug the night tests found (entry 345):

`kernel/abi/src/trace.rs:295-316`
```rust
    pub fn read(&self, from: &mut [u64], mut each: impl FnMut(Event)) -> u64 {
        let mut lost = 0;
        for (cpu, place) in from.iter_mut().enumerate().take(self.cpus) {
            let start = *place;
            let end = self.written(cpu);
            // Only the last `slots` can still be there.
            let first = start.max(end.saturating_sub(self.slots));
            lost += first - start;
            *place = end.max(start);
            for number in first..end {
                match self.get(cpu, number) {
                    Ok(event) => each(event),
                    Err(true) => lost += 1,
                    Err(false) => {
                        *place = number;
                        break;
                    }
                }
            }
        }
        lost
    }
```

`get` returns `Err(true)` if the ring came round past the slot (truly lost) and `Err(false)` if the slot is not finished yet. Before entry 345, `Err(false)` was also counted lost and stepped over. When an interrupt finished event n+1 while event n was still being written, `written` already said n+2; a read in that moment skipped event n forever, though it was whole a microsecond later. `trace64-test` failed once with `4894 events (1 lost)` - in two seconds, with a reader every tenth of a second, the ring could not have come round. Now an unfinished slot stops that CPU's read there, and the next read (a tenth of a second later) starts with it. The host test `an_event_being_written_is_read_next_time_not_lost` fails with the old code and passes with the new.

**The `trace` program** switches tracing on, reads every tenth of a second, and switches it off after `-s SECONDS` (1 to 60). It counts by kind, CPU and process as it goes and keeps only the last `-e` events. If tracing is already on, another `trace` is recording, and it says so and leaves. Reading every tenth of a second matters: the first version read once at the end and lost 730 of about 4000 events (entry 168).

```
trace: 1.99 s on 2 CPUs: 3994 events (0 lost)
  by kind:  syscall 1973  send 165  receive 164  switch 620  fault 35  interrupt 1037
  by CPU:  cpu0 2287  cpu1 1707
  by process:
        0 kernel       949
       43 e1000        815
       49 ?            786
```

A `?` is a process that ended before `trace` asked for the names.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Permission to trace | Holding the memory handle | A new system call and right: the handle already is the permission (entry 168) |
| Concurrency | Per-CPU rings, atomic numbers, sequence written last | Locks: a trace point may be in an interrupt or mid-switch (entry 168) |
| Cost when off | One load and a branch | Always recording: the points sit on the hottest paths; `schedbench64-test` and `times64-test` were run to check (entry 168) |
| Reading | Every tenth of a second, from where the last read stopped | Once at the end: a ring of 2048 held about one second of a busy boot, and 730 events were lost (entry 168) |
| A switch's value | The process arriving, recorded before the current thread changes | The thread's address: events showed kernel addresses, not processes (entry 168) |
| An unfinished slot | Left for the next read | Counted lost: it was whole a moment later, and the test saw "1 lost" now and then (entry 345) |

### See it work

At TheTaaJ's shell (from entry 168):

```
trace
trace -s 2 &
ls
```

The first records one second and shows every kind counted, by CPU and process, and the last 20 events; the second shows `ls` among the processes, with sends and receives to `fs`. Two `trace` at once: the second says `trace: tracing is on already - another trace is recording`.

On the host, `make trace64-test` (and `make aarch64-trace-test`) types `trace -s 2 -e 12 &`, then `ls`, then `trace -x`, and checks every kind on both CPUs with none lost, and the last 12 events each with time, CPU, process, kind and value. The host tests: `cd kernel/abi && cargo test trace` runs five, ending `test result: ok. 5 passed`.

### Read more

- [168 Tracing: what the kernel does, on every CPU](../docs/journal/168-tracing.md)
- [345 An event being written was counted lost by trace](../docs/journal/345-trace-read.md)

---

## 8. The profiler

### The idea

A **profiler** answers "where does the time go?". A **sampling profiler** does it statistically: at regular moments (here, every timer interrupt) it records where each CPU is - the instruction address it was interrupted at. Places that run a lot appear in many samples. Group the samples by function and you get a ranking. The other kind, an **instrumenting profiler**, adds code to every function's entry and exit; it is exact but changes what it measures.

Sampling has a classic trap: the samples must be taken *uniformly in time*. If idle CPUs are sampled more often than busy ones, idle looks bigger than it is. The fix is to **weight** each sample by the time it stands for.

### An analogy

A manager who walks through the office every ten minutes and notes what each person is doing at that instant. After a week, the notes show where the team's time goes, without anyone keeping a timesheet. Where the analogy breaks: if the manager visits the quiet room more often than the busy one, the notes overcount quiet time - which is exactly the bug the first `profile` had.

### How TheTaaJ does it

The sample is tracing's seventh event kind, written from the timer interrupt's frame: on a PC, `tracing::point(abi::trace::kind::SAMPLE, frame.rip)` when the vector is the timer's (`idt.rs:465-470`). On AArch64 the frame is at the exception's entry, which does not know which interrupt came, so a sample is written at every interrupt (mostly the timer's).

**Names.** The kernel's symbol table (section 1) is copied, 64 KiB, into a memory object and offered with the trace rings; `init` registers it as `trace.symbols`. Kernel addresses (the top half) are named by function; program addresses are grouped by program and address, since programs are built stripped.

**Weighting.** Entry 169's first version counted samples: `forever` had 24% though it kept one CPU of two busy. A sleeping CPU is woken by one-shot timers for its sleeps as well as by the 100 Hz tick, so idle was sampled more often. Each sample now stands for the time since its CPU's last sample:

`user/src/bin/profile.rs:112-118`
```rust
            samples += 1;
            // The time since this CPU's last sample - a tick (10 ms) for
            // the first, and at most two: a CPU asleep for long was not
            // anywhere in particular.
            let previous = last.get_mut(usize::from(event.cpu)).and_then(|l| l.replace(event.time));
            let weight = previous.map_or(10_000_000, |p| event.time.saturating_sub(p).min(20_000_000));
            total += weight;
```

`Option::replace` puts the new time in and hands back the old one, in one step. After the fix, `forever` had 49.9%: one CPU's two seconds.

```
profile: 1.99 s on 2 CPUs: 846 samples (0 lost)
  by program:
     50.1%    2010 ms      0 kernel
     49.8%    1995 ms     48 forever
  the 5 busiest places:
     49.1%    1971 ms  kernel  kernel64::threads::idle_loop
     48.4%    1939 ms  forever (48)  at 0x40043b
      1.3%      55 ms  forever (48)  at 0x400439
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How samples are delivered | A seventh kind of trace event, in the same rings and handle | A separate mechanism: the rings, the permission and the reader already existed (entry 169) |
| Where the table lives | `abi::symbols`, shared by kernel and profiler | A second copy of the parser: the backtraces did not change with the move (entry 169) |
| What a sample counts | The time since its CPU's last sample, at most 20 ms | One per sample: idle CPUs are sampled more often, so idle was overstated (entry 169) |

Still missing (entry 169): a faster sample than the 100 Hz tick, and call stacks.

Added by fs-pages-1:

| Option | What it does |
|---|---|
| (always) | Only the samples are recorded: the trace header's `only` word (offset 32) says which kinds the kernel writes. With every kind on, a file request was 55 us without the profile and 200 us under it, and the rings lost most events. |
| (always) | A second table under "by program", "in the kernel, for": the kernel's time by the process the CPU was running then. |
| `-p NAME` | Only the places of the processes named NAME: their own addresses, and the kernel's functions while one of them ran. |
| `-r` | Every place counted, one `raw` line each (its time and its samples), for `tools/profile-names.py` on the host. |

`tools/profile-names.py LOG --map fs=fs.map` names a program's addresses from the linker's map of the same build (`-C link-arg=-Map=...`, the binary checked to be identical; a build with `strip = false` lays the code out differently), with the kernel's `aslr=off`. With `--samples` it ranks by samples counted plainly. Use that for busy code. A CPU idle with its ticks stopped is sampled once as it wakes, often just inside the woken thread's wait in the kernel, and that one sample stands for the whole idle span.

### See it work

At TheTaaJ's shell:

```
forever spin &
profile
```

shows `forever` about half the time on two CPUs, at one or two addresses, and `kernel64::threads::idle_loop` the other half. `profile -s 10 -n 30` records ten seconds and shows the 30 busiest places.

On the host, `make profile64-test` (and `make aarch64-profile-test`) types `forever spin &`, `profile -s 2 -n 6`, `profile -x`, and requires `forever`'s places to add up to about half: 40% to 60% on a PC, 35% to 70% on emulated AArch64, whose idle CPU's timer comes late on a busy host (entry 325). On AArch64 the busy loop is two instructions, so its time is split between two addresses, and the check adds them.

### Read more

- [169 A profiler: where the CPUs spend their time](../docs/journal/169-profiler.md)

---

## 9. The debugger: stop a program, registers, memory, breakpoints

### The idea

A **debugger** controls another program: it can stop it, read and change its registers and memory, and make it stop at a chosen instruction - a **breakpoint**. On Unix the mechanism is `ptrace`. Three pieces of theory:

- **Who may debug whom.** Reading another program's memory is a very strong power. In a capability system the natural answer is a *right* on the process handle: whoever holds a handle with that right may debug.
- **Where a thread stops.** A thread cannot be frozen at an arbitrary instant safely (it may hold a kernel lock). A clean place is the moment it is about to return to user mode: its user registers are all saved in a frame, and it holds nothing.
- **Software breakpoints.** The debugger overwrites the first byte of an instruction with a special one-byte instruction (`int3`, byte `0xCC`, on x86_64; `brk #0` on AArch64) that traps into the kernel. When it traps, the debugger puts the original byte back. On x86_64 the CPU reports the address *after* the `int3`, so the program counter must be moved back by one before continuing.

### An analogy

A film director with a remote control for an actor: "freeze" (stop), "show me what you're holding" (registers), "let me see your notes" (memory), and a chalk mark on the floor (breakpoint) that makes the actor freeze when they step on it. To let the actor go on past the mark, the director rubs it out first - and if they want the actor to stop there again next time, they must draw it again. That last part is exactly how TheTaaJ's `debug` works, because it has no single-step to step over a breakpoint and put it back.

### How TheTaaJ does it

**The capability.** `rights::DEBUG` is a right on a process handle. The handle `PROCESS_SPAWN` returns to whoever asked for a program now carries it, so only the one who started a program can debug it, and a copy made without the right cannot. The call is `process_debug(process, op, a, b, c)` (`call::PROCESS_DEBUG`, number 48) with operations `STOP`, `WAIT`, `CONTINUE`, `READ` and `WRITE` (up to 4096 bytes), `GET_REGISTERS` and `SET_REGISTERS`.

**Where a thread stops.** Every return to a program - from a system call, an interrupt or a fault - already passed through `signals::on_return` (to deliver signals). Its first step is now `crate::debug::checkpoint(frame)` (`signals.rs:94-102`):

`kernel/kernel64/src/debug.rs:55-83`
```rust
/// On the way back to the program: if the process is to stop, this
/// thread stops here until it is let go, its registers given to the
/// debugger - and back, as the debugger left them.
pub fn checkpoint(frame: &mut impl UserFrame) {
    let Some(process) = process::current() else { return };
    let number = {
        let mut state = process.debug.lock();
        if !state.stop {
            return;
        }
        let number = state.next;
        state.next += 1;
        let context = frame.context();
        let (reason, address) = state.pending.take().unwrap_or((reason::ASKED, context.pc));
        state.stopped.push(Stopped { number, context, changed: false, reason, address, reported: false });
        number
    };
    CHANGED.wake_all();
    // Until let go - or killed: then the return path ends it.
    // (Cut short by a signal, it goes on: its next return stops it again.)
    let _ = CHANGED.wait_while(|| process.debug.lock().stop && !process.kill_requested());
    let mut state = process.debug.lock();
    if let Some(at) = state.stopped.iter().position(|s| s.number == number) {
        let stopped = state.stopped.remove(at);
        if stopped.changed {
            frame.restore(&stopped.context);
        }
    }
}
```

The block `let number = { ... };` is a Rust idiom: the lock guard `state` lives only inside the braces, so the lock is released at the closing brace, *before* the thread waits. Waiting while holding the lock would block the debugger forever. `frame.context()` copies the saved user registers into a `signal::Context` (the same type signals use); `restore` copies them back if the debugger changed them. A thread asleep in a system call stops when the call returns.

**Breakpoints.** On a PC, a program could not execute `int3` at all before: every gate of the interrupt table allowed only ring 0, so a program's `int3` was a general protection fault. The breakpoint's gate now allows ring 3:

`kernel/kernel64/src/arch/x86_64/idt.rs:458-462`
```rust
    // A program may take the breakpoint (`int3`) itself - a debugger's
    // breakpoint is one in its code (K142): its gate allows ring 3 (DPL
    // 3). Any other vector a program raises with `int N` is still a
    // general protection fault.
    (*idt).0[BREAKPOINT as usize].attributes = INTERRUPT_GATE | 0x60;
```

The `0x60` sets the gate's **DPL** (descriptor privilege level) to 3. When the breakpoint fires in a program under a debugger, `debug::breakpoint(address)` (`debug.rs:89-98`) sets the process's `stop` flag and a pending reason `BREAKPOINT` at that address, so the checkpoint on the way back stops this thread first. The exception handler calls it with `frame.rip - 1`, the `int3`'s own address. Without a debugger attached, the breakpoint is passed over as before. On AArch64 the saved address is the `brk` itself, and code written through the kernel's map is followed by an instruction-cache invalidation.

**The `debug` program** (on the disk) starts the program through `init` with its own output, gets the handle with `DEBUG`, and reads commands a line at a time: `stop`, `wait [TICKS]`, `cont`, `regs`, `x ADDR [N]`, `w ADDR BYTE...`, `break ADDR` or `break pc`, `kill`, `quit`. Setting a breakpoint reads the original bytes and writes the breakpoint instruction. Continuing from one (`cont`, lines 91-110 of `user/src/bin/debug.rs`) writes the original bytes back with `op::WRITE`, sets the stopped thread's pc back onto the address with `op::SET_REGISTERS`, and sends `op::CONTINUE`; the breakpoint is gone until set again. `WRITE` works on the program's code too: each process's code pages are its own copy, so nobody else sees the change.

```
  debug                         kernel                                forever
  -----                         ------                                -------
  stop  ---- PROCESS_DEBUG(STOP) --> state.stop = true
                                                         <-- next return to user: checkpoint()
                                    stopped.push(context), wake CHANGED, wait...
  wait  ---- WAIT --------------->  "thread 0 stopped as asked, at A"
  break pc -- READ A, WRITE A=CC ->
  cont  ---- CONTINUE ----------->  stop = false, wake                    runs, reaches A: int3
                                    breakpoint(A): stop = true, pending   stops at checkpoint
  wait  ---- WAIT --------------->  "thread 1 stopped at a breakpoint, at A"
  cont  ---- WRITE A=orig, SET pc=A, CONTINUE ---------------------------> runs on
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who may debug | A `DEBUG` right on the handle the launcher gets | A global debug privilege: in a capability system, the one who started a program is the natural holder (entry 170) |
| Where threads stop | At the return to user mode, in `signals::on_return` | Freezing a thread anywhere: every return already passed there, with the registers saved (entry 170) |
| Registers | As a `signal::Context`, the type signal delivery uses | A new register format: the conversion already existed (entry 170) |
| Going past a breakpoint | Remove it, set pc back, continue; set it again to catch it again | Single-stepping: not built yet (entry 170) |
| A program's `int3` | The breakpoint gate opened to ring 3 | Leaving it ring 0: a program's `int3` was a general protection fault (entry 170) |
| The gdb stub on a real PC | A separate item (K198, section 10) | In the same branch (entry 170) |

Limits (entry 170): a debugger that ends leaves its program stopped (`kill` from the shell ends it); no single-stepping; program addresses have no names; no AArch64 test runs `debug` yet (listed in `docs/tier1-tests.md`).

### See it work

At TheTaaJ's shell, the session `debug64-test` types (from `kernel/kernel64/scripts/debug-test.sh`):

```
debug forever spin
stop
regs
x pc 16
break pc
cont
wait
regs
cont
stop
quit
```

What the test requires: `debug: started forever; commands: ...`; `debug: thread 0 of pid N stopped as asked, at A`; `regs` giving `pc A  sp ...  flags ...` and the general registers; 16 bytes of code at `A`; `debug: a breakpoint at A`; `debug: thread 1 of pid N stopped at a breakpoint, at A`; then `regs` showing `pc A+1` (just after the `int3`); after the second `cont`, a second "stopped as asked" (it went on past the breakpoint); and `quit` ends `forever` by request, never by a fault. On the host: `make debug64-test`.

### Read more

- [170 A debugger: stop a program, read its registers and memory, catch it at a breakpoint](../docs/journal/170-debugger.md)

---

## 10. The gdb stub: gdb on the kernel over serial

### The idea

**gdb** (the GNU debugger) can debug a program on another machine through its **remote serial protocol** (RSP). The machine being debugged runs a small piece of code, the **stub**, that understands a few packet types: read registers, write registers, read and write memory, set a breakpoint, continue, step one instruction. Each packet is framed as `$data#cc`, where `cc` is the sum of the data bytes modulo 256 in two hex digits; the other side answers `+` (got it) or `-` (send again). Ctrl+C is the single byte `0x03`.

QEMU has a gdb server built in, so a kernel in QEMU can always be debugged. A *real* PC has nothing like it. A stub inside the kernel gives the same powers on real hardware, over a serial cable.

Single-stepping on x86 uses the **trap flag** (bit 8 of `rflags`): with it set, the CPU runs one instruction and then raises a debug exception (vector 1).

### An analogy

A remote mechanic on the phone: "read me the gauges" (registers), "what's written on that part" (memory), "call me when the engine reaches this point" (breakpoint), "turn the key once" (step). The person at the car (the stub) knows only how to read gauges and turn keys; all the understanding is at the other end of the line (gdb, with the kernel's debug information). Where it stops being accurate: a mechanic's helper can keep working while on the phone; the stub stops the CPU it runs on while gdb is in charge - but, here, only that CPU: the others run on.

### How TheTaaJ does it

The protocol is pure code in `kernel64::gdbstub`, tested on the host: packets, registers in gdb's x86-64 layout (16 general registers, rip, eflags, six segment registers), memory reads and writes (`E14` where nothing is mapped), software breakpoints (`Z0`, `z0`), `c`, `s`, `D`, `k`, and the queries gdb sends when it connects. Anything else gets the empty answer, which gdb takes as "not supported". Framing a packet (`gdbstub.rs:148-157`) is one line of arithmetic: `data.iter().fold(0u8, |s, &b| s.wrapping_add(b))` - `fold` walks the bytes keeping a running value, and `wrapping_add` adds modulo 256 (a plain `+` on `u8` would panic on overflow in a debug build).

The PC side (`arch/x86_64/gdb.rs`) exists only in a kernel built with the `gdb-stub` Cargo feature; normal builds do not even compile it. It uses COM2 (port `0x2F8`), polled, since COM1 is the kernel's log. Memory is reached by **walking the page tables by hand** from CR3, without locks, so that an address with nothing there is answered `E14` instead of faulting inside the stub. Since k225-rest-2 only the machine's own memory is reached that way (`mm::is_ram`, the memory map's memory plus the kernel and what the loader handed over), mapped write-back. The direct map covers all of a PC's first 4 GiB, devices' registers too, and reading a register can change the device. Below 1 MiB only what the firmware's map calls usable counts, and never 0xA0000 to 1 MiB: the screen's window, option ROMs and the BIOS (`memory::ram::pc_pieces`). Write-back is read from the page's PAT index in IA32_PAT (`gdbstub::x86_write_back`), not from PCD and PWT alone. Of eflags gdb may change only the arithmetic flags, TF and RF. A breakpoint goes into the kernel's code, which is read-only where it runs, through the direct map. At boot it waits for gdb, on COM2 or the kernel's network card, unless Secure Boot is on (below):

`kernel/kernel64/src/arch/x86_64/gdb.rs:247-269`
```rust
pub fn wait_at_boot() {
    if !crate::efi::gdb_stub_allowed() {
        return;
    }
    // The stub made only once it will be waited on (k225-rest-2's third
    // review): refused, no stub is left for a later breakpoint to enter.
    if crate::netcons::on() {
        if !crate::netcons::gdb_allowed() {
            return;
        }
        *STUB.lock() = Some(Stub::default());
        OVER_NET.store(true, Ordering::Release);
        kprintln!("[gdb] waiting for gdb over the network, on the kernel's card's UDP port 6667 (tools/netdebug.py --gdb-socket PATH, then target remote | nc -U PATH)");
    } else {
        *STUB.lock() = Some(Stub::default());
        init();
        kprintln!("[gdb] waiting for gdb on COM2, the second serial port (target remote ...)");
    }
    ATTACHED.store(true, Ordering::Release);
    // SAFETY: a breakpoint: the exception handler takes it to `enter`.
    unsafe { core::arch::asm!("int3") };
    kprintln!("[gdb] going on");
}
```

The kernel stops itself with its own `int3`. The exception handler hands kernel breakpoints and single steps to the stub while gdb is attached:

`kernel/kernel64/src/arch/x86_64/idt.rs:663-669`
```rust
    // The gdb stub (K198): the kernel's own breakpoints and steps are
    // gdb's while it is attached.
    #[cfg(feature = "gdb-stub")]
    if (frame.vector == BREAKPOINT || frame.vector == 1) && frame.cs & 3 == 0 && super::gdb::attached() {
        super::gdb::enter(frame);
        return;
    }
```

`frame.cs & 3 == 0` means the trap came from ring 0 (the kernel), not from a program. At a breakpoint of the stub's own, rip is moved back onto it, as gdb expects. Another CPU may take a breakpoint while gdb, stopped on this one, removes it. That CPU then waits for the stub's lock, and by the time it has it the byte is the instruction again. Since k225-rest-2 it is not a stop: rip goes back one byte and the instruction runs, where before it went on from the instruction's second byte. After `D` (detach) the breakpoints are removed and the kernel's own breakpoints are passed over again. A panic with gdb attached stops for gdb after printing its report (section 1's panic handler).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which port | COM2, polled | COM1: the kernel's log is there (entry 184) |
| Reading memory | Walking the page tables by hand | Plain pointer reads: a bad address would fault inside the stub (entry 184) |
| In which kernels | Only with the `gdb-stub` feature | Always compiled in: normal builds are unchanged (entry 184) |
| What is supported | Registers, memory, software breakpoints, continue, step, detach | Hardware breakpoints and watchpoints (`Z1` to `Z4`): not yet (entry 184) |
| Which CPUs stop | The one that stopped; the others run on | Stopping every CPU: gdb sees one thread (entry 184); breakpoints are written while they run (the limit under gdb on AArch64) |
| Who may be gdb over the network | With `token=`, whoever proves it has the token, every datagram after tagged with a key made from it; without, nobody, unless `netdebug=...,insecure` says the first sender's MAC may be (k225-rest-2's third review) | The token sent as it is, and the session bound to a MAC (the second round): anyone on the network saw it, and a MAC is easily sent by another; and guessing from a hypervisor bit, since a virtual machine's network can be a real one |
| A breakpoint removed while another CPU was on its way to it | That CPU runs the instruction again, no stop (k225-rest-2) | Stopping the other CPUs while gdb is attached: more machinery for the same safety |
| A register the stop's frame cannot carry back (AArch64's sp, cpsr past its flags; x86's segments) | Refused, `E14` (k225-rest-2) | Saying OK and dropping it, as before: gdb then shows a value the kernel never had |
| Where a gdb-stub kernel may wait | Not under Secure Boot: it asks the firmware and says so, and a UEFI boot it cannot ask is a no (k225-rest-2) | A `compile_error!` for release or signed images: every kernel here is built with `--release` and signed, test kernels too, so nothing at compile time tells a test image from one for a real machine |

Not yet (entry 184): tested on a real PC with a cable; AArch64 has no stub; Ctrl+C reaches the kernel only when it is stopped (the stub polls).

### Over the network instead of a serial port (K225)

Many machines have no serial port at all, but nearly all have a network card. With `netdebug=OURS,HOST[:PORT]` on the command line (`netdebug=10.0.2.15,10.0.2.2:6666`), the kernel keeps the first Intel gigabit card for itself (`netcons.rs`; entry 837). That card is never handed to init: the network service uses another card, or none. Every piece of the log then goes to HOST as a UDP datagram as well as to the serial port, and so do a stopping kernel's last words. `tools/netdebug.py` on the host receives them. The card is **polled**, never interrupted for, so it works with interrupts off and with every service dead, which is exactly when it is wanted. This is the idea behind Linux's netconsole and Windows' KDNET.

A `gdb-stub` kernel with `netdebug=` waits for gdb on the card instead of COM2 (entry 838). gdb's packets come to UDP port 6667, and `tools/netdebug.py` carries them: `--gdb-socket PATH` gives gdb a Unix socket of this user's alone (0600; `target remote | nc -U PATH`), and `--gdb PORT` a TCP port on 127.0.0.1 whose client must give the token first (k225-rest-2's third review; a scripted client can, gdb cannot).

**On AArch64** (netdebug-aarch64-1) the log goes the same way, from an e1000 on the PCI Express bus the device tree describes. The kernel places the card's BAR as it would for a driver. It takes the card only where the bus sees the CPUs' caches, because the card's rings are ordinary cached memory:

`kernel64/src/netcons.rs`
```rust
    // The rings are cached memory (below): a card that does not see the
    // CPUs' caches would read old descriptors and write under the caches.
    if !pci_sees_caches() {
        kprintln!("[netdebug] {} {model}: the PCI bus does not see the caches ({NOT_SEEN}) - not used", device.address);
        return None;
    }
```

A bridge without `dma-coherent` in the tree is refused with that line, and the card goes to init like any other. Since k225-rest-2 the kernel then tries a virtio card in the tree's places, as it does when the PCI bus has no card for it, or when the PCI card did not start. A card whose start failed is given back whole (`Claim` in `netcons.rs`). First its bus mastering goes off. Then the kernel waits for its transactions in flight (Transactions Pending, PCI Express's or, on a function that is not Express such as the I219, Advanced Features'; up to 100 ms), and resets it with a Function Level Reset if it has one and Linux does not list it as hung by one (`pci::NO_FLR`, from Linux's `quirk_no_flr`; the 82579LM and 82579V among them). After the reset what it cleared is written back, as Linux's `pci_restore_state` does: the BARs and ROM BAR, the interrupt line, Device Control (payload and read request sizes, relaxed ordering, no snoop), Device Control 2 in a version 2 capability (completion timeout, ARI, LTR), MSI's registers and MSI-X's control, then the command with bus mastering still off (`pci::quiesce`; k225-rest-2's second, third and fourth reviews). MSI-X's table is in the card's own memory and is not put back: the next driver writes it. A card with no reset is stopped only by its bus mastering, so every start refuses before it turns its receiver and transmitter on, and a virtio start refused after its queues are given resets the card (`open_kept`'s comment lists each). Then its pages come out of the IOMMU, the whole of each range even when the mapping failed part way (`iotables::Tables::map_all` maps all or nothing), and are freed. Last, the card is handed to init like any other (`[netdebug] 00:02.0 82540EM: ... - not used, given back to init`). Before, it stayed the kernel's, its pages lost, and init's driver could not have it. Since k225-rest-1 the card may also be a virtio network card in one of the tree's virtio-mmio places, on AArch64's and RISC-V's `virt` alike, through either of their register interfaces (version 1, QEMU's default, or 2). A PCI card is still preferred. The kept place is never handed to init, and the boot says so (`[virtio] 0x...: kept by the kernel for debugging over the network, not handed to init`). On RISC-V the rule is the other way round: its devices see the caches unless the tree says `dma-noncoherent` (on the device or a node above it), as the kernel's own DMA assumes, and QEMU writes neither word on its places. A RISC-V tree that does say `dma-noncoherent` has its card refused (k225-rest-2; `netdebug::sees_caches` has both rules).

**gdb on AArch64** (k225-rest-1). A `gdb-stub` AArch64 kernel booted with `netdebug=` waits for gdb on the card, as a PC's does (`arch/aarch64/gdb.rs`, the same protocol code, `kernel64::gdbstub`). There is no second serial port to fall back on, so without a card it says so and goes on. The registers are gdb's `org.gnu.gdb.aarch64.core` (x0-x30, sp, pc, cpsr), and the stub hands gdb that target description (`qXfer:features:read`). A breakpoint is `brk #0`, four bytes, written as one aligned 32-bit store so that no other CPU ever fetches half of it, and only at an instruction's address (`Z0` elsewhere is `E14`). The CPU saves the `brk`'s own address, so a stop at one of gdb's breakpoints stays there. The stub's own stops (the boot's wait, a panic) are `brk #0x4744` and are reported just past it. Any other `brk` is not gdb's: since k225-rest-2 it goes the kernel's usual way, as it would without gdb. A step sets MDSCR_EL1's SS and KDE with the saved PSTATE.SS. For that one instruction PSTATE.D is cleared, because no step is taken while debug exceptions are masked, and PSTATE.I is set, so an interrupt is not stepped into. At the step's stop all of it goes back as it was, MDSCR_EL1's SS too: a program being stepped by its debugger may have it on. The step's state is kept for each CPU, since MDSCR_EL1 is each CPU's own. A known limit: the other CPUs run on while gdb has one stopped, so a breakpoint is written into code they may be running. The single aligned store means they see the old instruction or the `brk`, and a CPU that took a breakpoint gdb then removed runs the instruction again. But nothing stops them for the write, as Linux's `stop_machine` would. That is the architecture's concurrent modification rule kept for `brk` only, which is one of the instructions it allows. Code is written through the direct map, then the data cache is cleaned and the instruction cache invalidated. An address is translated by the CPU itself (`at s1e1r`), and refused if PAR_EL1 says Device memory or the address is not the machine's memory (`kernel64::gdbstub::aarch64_par`, `mm::is_ram`): a device's register read through the cached direct map can hang the machine. sp is not written back (the stop's frame is on the stack sp names), so gdb's write of it is refused rather than acknowledged.

**Not under Secure Boot** (k225-rest-2). A `gdb-stub` kernel lets anyone who can send it a datagram, or reach its COM2, read and write all of its memory. It is for a test machine on a network of its own, never a shared one. A machine that enforces Secure Boot runs only kernels it trusts, and a stub like that makes any kernel untrustworthy, signed or not. So before it waits, the stub asks the firmware for its `SecureBoot` variable (`efi::gdb_stub_allowed`, UEFI's GetVariable). If it is on, or the firmware will not say, the kernel says why and boots on without the stub. Since the second review of k225-rest-2 that includes a UEFI boot whose firmware the kernel cannot reach at all: an older signed loader that hands over no runtime services, or tables that could not be made. Only a BIOS boot, a firmware without the variable, or a read of 0 lets it wait. A PC's boot says which it was (the boot info's method; anything but BIOS counts as UEFI). On AArch64 a UEFI boot is one whose /chosen has any of TheTaaJBoot's UEFI properties, or Linux's `linux,uefi-system-table`:

```
[gdb] Secure Boot is on, or the firmware would not say (Value(1, 1)): a kernel built with the gdb stub does not wait for gdb here - it is for test machines, never a shared network
```

Off, it says `[gdb] Secure Boot: off` and waits; firmware with no such variable (OVMF's usual build) is the same, `[gdb] Secure Boot: the firmware has none`. Booted without UEFI there is nothing to ask (`[gdb] Secure Boot: no UEFI firmware to ask`).

And over the network a **token** (k225-rest-2's second, third and fourth reviews): `netdebug=OURS,HOST[:PORT],token=HEX` (32 to 64 hex digits: 16 bytes at least) names a secret the host has too. The token itself never goes on the wire. The host says hello with a nonce of its own (`H`), the kernel answers with a fresh one (`C`), and the host proves it has the token with HMAC-SHA256(token, the kernel's nonce || the host's || `taaj-gdb`) (`A`): both nonces, so a hello whose nonce was changed on the way gets nowhere. The kernel's nonce is HMAC-SHA256 of a counter and the clock under 32 bytes drawn from its generator when the card was started - not from the generator itself, whose lock a CPU the stub stopped may hold. One answer per challenge, a wrong one included - but an answer is checked against the challenge's kernel nonce first, so a stale or guessed one is dropped and the challenge stays: only someone who saw this challenge, on the path and so able to drop the host's datagrams anyway, can use it up with a wrong answer, and the host's next hello gets a new one. The same hello again (the host says it each half second until answered) gets the same challenge again, so the answer to it still passes when the kernel is polled seldom. Then every datagram, both ways, is `D`, an 8-byte sequence number and the first 16 bytes (128 bits) of an HMAC-SHA256 over the kernel's nonce, the direction (`h` from the host, `k` from the kernel), the number and the payload. Its key is HMAC-SHA256(token, `taaj-gdb-session` || both nonces). The kernel drops a datagram whose tag is wrong, whose number is not above the last it took (a replay, or an old one), or that comes with no session; the host does the same with the kernel's. Five minutes with no good datagram end the session, and the host sends an empty one each minute to keep it. Another machine's hello does not end a session either: only a good answer starts a new one. The SHA-256 and HMAC are the kernel's own (`sha256.rs`), the portable form of the system's `crypto` crate's, checked against FIPS 180-4's and RFC 4231's cases and against Python's `hmac` (`tools/netdebug.py` computes the same). `tools/netdebug.py` reads the token from a file (`--token-file`, with a warning if its group or others may read it) or `TAAJ_GDB_TOKEN`, never its command line, which every user of the machine can read; it takes one gdb at a time, and closes a second connection while one is open - unless the open one is a TCP client that has not given the token yet, which then gives up its place; such a client has 3 seconds to give it. The session is **authenticated, not encrypted**: nobody without the token can speak for gdb, but what gdb reads of the kernel's memory, registers included, crosses the network in the clear for anyone on it to see.

Without a token the kernel does not wait for gdb on the network at all: `[gdb] netdebug= has no token=HEX (nor insecure): gdb is not waited for over the network - anyone on it could be gdb` (`netdebug::gdb_over_network_allowed`). Before k225-rest-2's third review a virtual machine was let wait without one, guessed from CPUID's hypervisor bit or QEMU's `virt`; a virtual machine's network can be a real one too, so nothing is guessed now. `netdebug=...,insecure` says it outright: then the first gdb datagram's MAC is the session's, and anyone on the network who speaks first is gdb (`tools/netdebug.py --insecure`, with `--gdb-socket` only). COM2 is as it was. A `compile_error!` was the other way offered. It would need to know at compile time which images are for real machines, and nothing here says that: every kernel is built with `--release`, and every one is signed, test kernels too.

The command line is in the boot log (`command line ...`), on the serial port, in the system log, over the network in the clear, and in init's copy. So every `token=`'s value is shown `(hidden)` there, and init is given the line with it hidden too (`netdebug::masked`). TheTaaJBoot's menus, BIOS and UEFI, list each entry's line with its token hidden the same way (`headers/boot/masktoken.h`); the kernel is still given it whole. Editing an entry (`e`) shows its line as it is, token included, at that console: the editors echo each key and step back over the line character by character, which a hidden value would put out of step. menu.cfg on the boot partition has it too. A line of 127 bytes, as many as TheTaaJBoot's menu and the device tree's copy keep, may have been cut: the boot says so, and a `netdebug=` that ends such a line is refused, since a token cut short would still read as one (`netdebug::maybe_cut`). Put `netdebug=` first on a long line.

**AArch64's Secure Boot question** (k225-rest-2's third review). A PC's kernel knows its loader's boot method; an AArch64 kernel has only the tree. TheTaaJBoot's UEFI loader now always writes an empty `taaj,uefi` property in /chosen, and when it cannot walk the firmware's tree to add it, a node of that name last in the root (`aarch64.c`, `PutUefi` and `PutUefiNode`). The kernel takes the boot for UEFI's unless it is known not to be: QEMU's `virt` (root compatible `linux,dummy-virt`) with no marker is QEMU's `-kernel`, and nothing else is (`efiruntime::booted_by_uefi`). An old loader, U-Boot's EFI, or a tree with none of the loader's properties is then a UEFI boot whose firmware the stub must ask, and with no runtime services to ask it does not wait. So a board booted by U-Boot's `booti`, with no UEFI at all, fails closed: it says `[gdb] Secure Boot is on, or the firmware would not say (NoFirmware, a UEFI boot): ...` and gdb is not waited for.

**Other cards** (k225-netdebug-1, k225-rest-1). Besides Intel's 8254x and the 82574L (QEMU's `e1000e`), the kernel keeps one of these:

- Intel's I219, the chipset's Ethernet on most PCs since 2015. Its own start comes first (`e1000::pch`, the i219 driver's crate: the semaphore shared with the Management Engine, the PHY out of ULP, the address from the NVM), then its rings.
- Realtek's RTL8111/8168 (the `rtl8168` crate), the revisions that crate drives.
- A Realtek RTL8139 (`netcons/rtl8139.rs`).
- A virtio network card (`netcons/vnet.rs`), either interface: modern, its registers in memory, on any machine, or legacy, I/O ports, on a PC.

Each is driven the least way that sends a frame and takes one in, polled. The real cards are preferred, so a machine with a real card and a virtual one keeps the real one. QEMU has neither an I219 nor an RTL8168, so those two are tested on the host against the crates' simulated cards, and are on the hand-test list for a real PC. Each card answers to one small trait:

`kernel64/src/netcons.rs`
```rust
trait Wire {
    fn receive(&mut self, pass: &mut dyn FnMut(&[u8]));
    fn send(&mut self, frame: &[u8]) -> bool;
    fn transmit_full(&mut self) -> bool;
}
```

**The boot's first lines** (k225-netdebug-1). The card starts well into the boot - after the memory manager, the clock and the IOMMU - and what the kernel said before that was only on the serial port, which is just what such a machine lacks. So from its first line the kernel keeps its log in a fixed 64 KiB ring in its zeroed data (no allocator exists yet), `kernel64::netdebug::early`. When the card is up the ring is handed to the link and closed under one lock, so a line said at that moment goes one way or the other, never both. When the host answers, those lines go first, each begun with `[late] `:

```
[late] Hello from TheTaaJ!
[late] 64-bit kernel, kernel_main at 0xffffffff8010c4a0
...
[netdebug] 00:02.0 82540EM kept by the kernel, 52:54:00:12:34:56 at 10.0.2.15: the log goes to 10.0.2.2:6666 too (UDP)
```

The ring keeps the first 16 KiB as they came and the last 48 KiB before the card. If a boot says more, the bytes in between are lost and one late line says how many, never silently. The lines on either side of that gap are kept whole or not at all.

`make netdebug64-test` boots a PC five times:

- the log;
- a stopping kernel's last words;
- gdb over the card, its session the token's challenge and tagged datagrams, gdb through netdebug.py's Unix socket, and the token in no log;
- the gdb-stub kernel under Secure Boot (OVMF's snakeoil firmware, the loader signed with its key by `sbsign`), where it must not wait;
- the same kernel with no token, where it must not wait either.

`make netdebug-cards64-test` boots it once on each other card: the 82574L, the RTL8139, a modern and a legacy virtio card. It then boots the 82574L once more on the I219's rings, from a kernel built with `netdebug-i219-rings`, and the e1000 once from a kernel built with `netdebug-fail-start`, whose start fails on purpose: init must get the card and bring the network up on it. `make aarch64-netdebug-test` boots QEMU virt seven times:

- the log over the e1000;
- a tree whose bridge is not `dma-coherent`, where the card must be left alone and a virtio-mmio card kept instead;
- the log over a virtio card on the PCI bus;
- the log over a virtio-mmio card, once with each interface;
- gdb over the e1000, the token's session through netdebug.py's TCP port;
- the same through AAVMF and TheTaaJBoot (k225-rest-2's third review): the loader's `taaj,uefi` makes the kernel ask the firmware, which says Secure Boot is off.

The host's gdb knows only x86, so the gdb boot is driven by `scripts/gdb-client.py`. It speaks gdb's protocol itself: the target description, registers, memory, a breakpoint, `continue`, a register written, a step, and detach. Since k225-rest-2 also what the stub must refuse: a packet longer than PacketSize, a write of sp, a breakpoint two bytes into an instruction; and after the step, cpsr's masks as they were. With `gdb-multiarch` installed, gdb itself runs the same session after it. `make riscv64-netdebug-test` boots RISC-V's `virt` three times: the log over a virtio-mmio card with each interface, then a tree with `dma-noncoherent` on its root (`scripts/dtb-add.py`), where the card must be left alone. Each checks that every kernel line after the card's own arrived at the host as the serial port has it, and every one before it arrived marked late, in order, once (`scripts/netdebug-early.py`).

### See it work

On the host, with gdb installed:

```
make gdb64-test
```

builds a `gdb-stub` kernel, boots it with QEMU's COM2 on a free TCP port, runs the real gdb in batch mode with the kernel's ELF file (`target remote`, `info registers rip rsp`, `bt 4`, `x/2xg $rsp`, `break *ADDRESS` of `kernel64::selftest::run`, `continue`, `info registers rip`, `bt 3`, `detach`), and checks the session in `build/gdb64.log.gdb`: the backtrace reaches `kernel64::kernel_main`, the breakpoint is hit with rip on `selftest::run`, gdb detaches, and the kernel says `[gdb] going on` and reaches `[kernel] idle`. Ends `gdb64-test passed`. Entry 250 fixed this test's flakiness under load: the old log was found before QEMU had even started, so gdb connected to nothing; old logs are now deleted before the boot.

By hand (from entry 184): a `gdb-stub` kernel in QEMU with `-serial tcp:127.0.0.1:1234,server=on,wait=off` as the second serial port, then `gdb kernel64 -ex 'target remote :1234'`: stopped in `wait_at_boot`; `bt`, `break`, `continue`, `detach`.

### Read more

- [184 A gdb stub: gdb debugging the kernel through a serial line](../docs/journal/184-gdb-stub.md)
- [250 Tests that pass under load](../docs/journal/250-sched-under-load.md) (bug 7: gdb ran before QEMU was there)
- [837 The kernel's log over the network](../docs/journal/837-netdebug-1.md), [838 gdb over the network](../docs/journal/838-netdebug-2.md), and netdebug-aarch64-1's entry (AArch64)

---

## 11. `ps` and handles

### The idea

A **handle leak** is a program (or a service on its behalf) that opens something and never closes it. In a capability system every open channel, memory object or process reference is a handle in some process's table, so counting handles per process is a direct way to see a leak. A leak test can count before and after: run a program, then check the totals are the same. The difficulty is the false alarm: something legitimate may be in flight at the moment of counting.

### An analogy

Counting the cutlery in a restaurant before and after a party. If a fork is missing, either a guest took it (a leak) or it is in the dishwasher right now (in flight). Counting per table - who has how many - tells you which. The analogy breaks only in that a channel "in the dishwasher" here is a handle inside a message, in nobody's table.

### How TheTaaJ does it

`ps`, built into the shell (`user/src/bin/shell.rs:1424-1459`), prints a line per process - PID, NAME, STATE (`running` or `ended (CODE)`), CPU time and, since entry 173, HANDLES from `ProcessEntry::handles` - and then the totals line `N processes, N threads, N channels`.

The boot tests type `ps` before running any program and again after the last, and fail if processes, threads or channels differ. About one `aarch64-keys-test` in ten failed with two channels more. Entry 173 made the test print both `ps` tables when that happens; the next night, the tables showed the shape every time (entry 179): `logd` one handle more, `fs` two, the disk driver two, two channels - a system-log write in flight, because typing `ps` is itself something new for the log. `check-boot.sh` now recognises exactly that shape and nothing else:

`kernel/kernel64/scripts/ps-leftovers.awk` (check-boot.sh runs it; before checkboot-leftovers-1 this was inline in check-boot.sh)
```awk
    if (d == 2 || d == -2) {
        s = d / 2; driver = ""; logd = 0; fs = 0; other = ""
        for (name in diff) {
            c = diff[name]
            if (c == 0) continue
            if (name == "logd" && c == s) { logd = 1; continue }
            if (name == "fs" && c == 2 * s) { fs = 1; continue }
            if (name ~ /^(blk|ahci|nvme|usb)$/ && (c == 2 * s || c == s) && driver == "") { driver = name; continue }
            other = name
        }
        if (other == "" && logd && fs && driver != "") {
            print "excused: the channels differ by a log write on its way at " (s > 0 ? "the last" : "the first") " ps, through logd, fs and " driver
```

Three more known differences were found later, each with its own exact shape: writes still in flight at the first `ps` (m4-all-1: channels *fewer* at the end, only in logd, fs and a disk driver); power's watch of its settings made after the first `ps` when settingsd answered late (one channel more, power and settingsd one handle each, and power's "watched again" line between the two `ps`); and a restarted fs's program images (checkboot-leftovers-1: the test restarts fs between the two `ps`, and the new fs keeps a sealed copy of each of the four programs started after that (ls, write, rm, forever), four memory objects more). Each is recognised and taken away on its own, and what is left is judged as if it had never been there. Two in one boot pass, as each would alone. Where a channel difference is let through, every handle must be accounted for; `make kernel64-test` runs `ps-leftovers-test.sh`, made-up tables for each case and for leaks beside them.

Any other difference still fails, with both tables in the test's output. Later, `logd` was changed to wait for the log to be quiet for 0.3 s before writing (section 4), which makes such a collision rarer still.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Diagnosing a 1-in-10 failure | Make the failing log say enough (both tables) | Running it again: a rare failure cannot be chased by repetition (entry 173) |
| The known harmless difference | Let through only its exact shape, and say so | Ignoring channel differences: a real leak would go with it (entry 179) |
| Two known differences in one boot | Each taken away on its own, the rest judged as if it were alone | A rule per combination: each one written only for 'no other process changed' failed when two came together (checkboot-leftovers-1) |
| The cure for good | Noted: a `ps` taken when the system is still | Asking `logd` to pause: not done; the harmless shape is let through instead (entry 179) |

### See it work

At TheTaaJ's shell, `ps` shows the table with the HANDLES column and the totals line, for example (from entry 173):

```
  PID  NAME        STATE           CPU  HANDLES
   35  init        running         0.015 s       79
   36  registry    running         0.007 s       20
```

On the host: `make aarch64-keys-test` (and `boot64-test`, `boot64-uefi-test`). Its output says nothing about channels, or now and then `check-boot: the channels differ by a log write on its way at ...`.

### Read more

- [173 Whose handles: ps shows them](../docs/journal/173-ps-handles.md)
- [179 Channels counted while the log is being written](../docs/journal/179-ps-log-write.md)

---

## 12. `/proc`

### The idea

**`/proc`** is a **pseudo-filesystem**: its "files" are not stored anywhere; their contents are generated when read, from the kernel's current numbers. On Linux, `/proc/uptime`, `/proc/meminfo`, `/proc/cpuinfo` and `/proc/PID/status` are read by countless programs, and `/proc/self/exe` ("where is my own executable?") is how compilers like clang and rustc find their libraries. Exposing state as files means any program that can read a file can read it - no special API.

### An analogy

A departures board at a station: it looks like a printed timetable, but every time you look it shows the current state. Nobody can write on it. The analogy breaks for `/proc/self`: a board shows the same thing to everyone, but `/proc/self` shows each reader *itself*.

### How TheTaaJ does it

A small service, `proc` (`user/src/bin/proc.rs`), built into the kernel image like `dev`, holds the `system` handle (which can only look) and serves a `Store` (the file-protocol interface that `fs` and `dev` also implement, chapter [10](10-storage-and-file-systems.md)). The text is generated at each request; a slice of it:

`fileserver/src/proc.rs:266-277`
```rust
        Ok(match file {
            "uptime" => {
                let per_second = info.ticks_per_second.max(1);
                let hundredths = |ticks: u64| ticks * 100 / per_second;
                let (up, busy) = (hundredths(info.ticks), hundredths(info.busy_ticks));
                format!("{}.{:02} {}.{:02}\n", up / 100, up % 100, busy / 100, busy % 100)
            }
            "meminfo" => format!(
                "MemTotal:  {:>10} kB\nMemFree:   {:>10} kB\nHeapUsed:  {:>10} kB\nHeapTotal: {:>10} kB\n",
                info.frames_total * 4,
                info.frames_free * 4,
                info.heap_used / 1024,
```

`stat` follows the same pattern; any other name is `NotFound`, and a kernel that does not answer is an error the program sees, never an empty file. `ProcStore` is generic over a `Source` trait (`ProcStore<S: Source>`): the service passes a source that asks the kernel; the host tests pass one with made-up numbers. This is a common Rust pattern for testing code that normally talks to hardware or a kernel. `PID/status` gives `Name`, `Pid`, `State`, `CPU` (ns), `Memory` (kB), `Threads`, `Handles` - the same numbers `top` shows - and `Group` (K100): the number of the scheduling group the process shares its CPU share in. Processes showing the same number share one fair share - one shell job's, or the group libc's `posix_spawn` made for a child; `none` means at the top, among the sessions. The number is for reading only: a group is reached through a handle, never through its number, and a number is never given to two groups while the machine runs.

**What the machine is** (K227) is the kernel's `machine_info` text (section 14), read at each request like the rest. `cpuinfo` gives, for each CPU, Linux's lines. On a PC these are `vendor_id`, `cpu family`, `model`, `model name`, `stepping`, `cpu MHz` (the top speed SMBIOS gives), `cache size`, `siblings` and `cpu cores`. On ARM, `model name` comes from the kernel's name for the part, and `CPU implementer`, `CPU architecture`, `CPU variant`, `CPU part` and `CPU revision` come from `MIDR_EL1`'s fields, as Linux prints them. Both get a `caches` line of their own. A kernel that does not say leaves the CPUs' numbers, never a made-up name. `devices` lists each PCI function the kernel found, one tab-separated line each: address, `vendor:device`, class, the driver with its process id (`-` for none), and what it is in words. Linux's `/proc/devices` lists device numbers instead; TheTaaJ has none, so the name is used for what a reader would look for there. `version` is one line, `TheTaaJ 0.6 (TheTaaJ COMMIT, TheKernel COMMIT, built DAY) MACHINE`: the same commits and day `sysinfo` shows, baked in by the Makefile when the service was built (`taaj::build!`). Anything not known, or not in its form, is `unknown`, so a script can split the line the same way every time.

The store says it is read-only (`Store::read_only`), so every channel to it is read-only and an open for writing is refused at once with `EROFS`, as on Linux. **`/proc/self` is resolved by libc**, not by the service: the service sees a channel, not a process, so it cannot know who is asking. libc turns `/proc/self/...` into `/proc/PID/...` before it asks; `/proc/self/exe` (the program's own file, by the name it was started from) and `/proc/self/fd/N` are answered by libc alone. A program in a box (`addroot_np`) has no `/proc`.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where `/proc` lives | A service, as `/dev` is | In the kernel: a program without libc still finds it, `ls /proc` lists it, and a child is handed it like any other mount (entry 188) |
| Writes | Refused at open with `EROFS` | Refused at the first write: on Linux the open fails (entry 188) |
| `/proc/self` | Resolved by the program's own libc | In the service: the asker is a channel, not a process - the same reason `/dev/stdout` is libc's (entry 188) |
| The numbers | Only what the kernel already gives through `system` | A new system call: none needed (entry 188) |
| What the machine is | The kernel's `machine_info`, the text `sysinfo` reads (K227) | The service asking CPUID itself: a second description that could disagree with `sysinfo`'s, and none at all on ARM |
| `/proc/devices` | The PCI functions and their drivers, in columns | Linux's device numbers: TheTaaJ has none |

Still missing (entry 188): `/proc/PID/fd`, `cmdline`, `maps`, `environ` for other processes; only the first 32 processes are listed; Rust programs on `taaj` (not libc) have `/proc/PID` but not `self`.

### See it work

At TheTaaJ's shell (from entry 188; `make run64` on the host, or `make run-aarch64`):

```
cat /proc/uptime
cat /proc/meminfo
ls /proc
cat /proc/PID/status
cat /proc/cpuinfo
cat /proc/devices
cat /proc/version
```

with a PID that `ps` shows: two numbers like `18.67 1.93`; `MemTotal`, `MemFree`, `HeapUsed`, `HeapTotal`; the processes' numbers as directories, then `cpuinfo meminfo stat uptime`; and that process's `Name`, `Pid`, `State` and numbers. `cpuinfo` names the CPU (under QEMU, `QEMU Virtual CPU` on a PC, `Arm Cortex-A72` on ARM), `devices` starts with the PC's host bridge at `00:00.0`, and `version` names the two commits. On the host: `cd fileserver && cargo test` (the store's tests, among the crate's), and `make handles64-test aarch64-handles-test`, which run `proc.c`'s 36 checks and the shell's `cat /proc/uptime` and `cat /proc/version`.

### Read more

- [188 /proc](../docs/journal/188-proc.md)

---

## 13. The benchmarks as instruments

### The idea

A **benchmark** measures how fast something is, so that later changes can say what they moved. In a project that runs its tests in virtual machines on busy hosts, a benchmark must not be a pass/fail test of *speed*: an emulated CPU or a loaded host is slower for reasons that have nothing to do with the code. So TheTaaJ's benchmark tests check that **every measurement ran and nothing failed**, and write the numbers to a summary table for the journal.

### An analogy

A bathroom scale: its job is to give a number, not to pass or fail you. You compare today's number with last month's. What a scale cannot tell you is whether the floor is level; for these benchmarks the "floor" is the host machine, which is why the journals note whether a number came from KVM or emulation.

### How TheTaaJ does it

Each benchmark is a program typed at TheTaaJ's shell during a boot; the test script collects its lines into `LOG.summary`:

`kernel/kernel64/scripts/ipcbench-test.sh:8-11`
```sh
# Each boot runs `with programs ipcbench all`. This checks that every
# measurement ran and that nothing failed - never how fast: a busy host
# or an emulated CPU is slower, and that is not a failure. The numbers
# go to LOG.summary, a table for the journal, printed at the end.
```

| Benchmark | Make target | What it measures | Journal |
|---|---|---|---|
| IPC | `make ipcbench64-test` | Round trips and message costs, on one CPU and two, on the PC and AArch64 | [186](../docs/journal/186-ipc-benchmark.md) |
| File system | `make fsbench64-test` | Small files, writes, a full volume and its mount time, and on the host the blocks each request writes | [190](../docs/journal/190-fsbench.md) |
| Scheduling | `make schedbench64-test` | A switch, a hand-off, a wake-up, a fair share, on 1, 2 and 4 CPUs | [116](../docs/journal/116-sched-bench.md) |
| Desktop | `make deskbench64-test` | A full-screen composition and drag (frames/s), and how long a key takes to show, with 1 and 4 CPUs | [147](../docs/journal/147-desktop-bench.md) |
| Network | `make netbench64-test` | TCP both ways, connections a second, against `netbench-host.py` on the host | [279](../docs/journal/279-net-2.md) |

These run in `make test64`; the tracing entry also ran `schedbench64-test` and `times64-test` to confirm that trace points switched off cost nothing visible (entry 168).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What a benchmark test checks | Every measurement made, nothing failed | A speed threshold: a benchmark that fails on a slow host is a flaky test (entry 279, citing entry 105) |
| Where numbers go | A summary table in the log, copied into the journal | Kept only in the test output: each later item says what it moved, against these (entries 116, 147, 186) |

### See it work

On the host, any of the targets in the table. Each prints its summary table at the end and keeps it beside its log (for the IPC benchmark, `build/ipcbench64.log.summary`); `make ipcbench64-test` ends `ipcbench64-test passed`. They take minutes, since they boot QEMU several times.

### Read more

- [116 The threads and scheduling benchmark](../docs/journal/116-sched-bench.md)
- [147 The desktop benchmark](../docs/journal/147-desktop-bench.md)
- [186 The IPC benchmark](../docs/journal/186-ipc-benchmark.md)
- [190 The file-system benchmark](../docs/journal/190-fsbench.md)
- [279 DHCP, DNS, and the network measured](../docs/journal/279-net-2.md)

---

## 14. What the system runs on: `sysinfo`, `lsdev` and About

### The idea

Before anyone can say why a machine is slow or a device is missing, they need to know what the machine is: its CPU, its maker and model, its firmware, which devices were found and which program drives each, and which build of the system is running.

### An analogy

The plate riveted inside a car's door: the maker, the model, the engine, the year. You read it before ordering a part.

### How TheTaaJ does it

The kernel answers one system call, `machine_info` (K227, entry 389), with text - one `key=value` line each (`abi::machine` lists the keys). Text, so that a later kernel can say more without a new call. It holds:

- the CPU: on a PC from CPUID (vendor, brand string, family, model, stepping, threads per core, caches); on AArch64 from `MIDR_EL1` (maker, part, revision);
- the machine and firmware: on a PC from **SMBIOS**, the firmware's table describing the machine - found by the kernel where a BIOS leaves it, or passed by the UEFI loader in the boot info's `Smbios` field; on AArch64 from the device tree's `model`;
- every PCI function and its driver: the program that asked it for its registers or interrupt.

Three programs show it: `sysinfo` (with the release, the commits and the day of TheTaaJ's commit baked in when it was built - the commit's day, not the build's, so that the same source makes the same image), `lsdev` (as `lspci -k` elsewhere), and the settings window's "About this system" page. `df` is not there yet: the file service has no request for a volume's free space.

### See it work

`make run64`, then `sysinfo` and `lsdev`. Automated: `make sysinfo64-test` (BIOS and UEFI) and `make aarch64-sysinfo-test`.

## Summary

- A kernel panic and a fatal CPU exception both stop the other CPUs, break the console lock, print what and where, and walk the frame-pointer chain into a backtrace named by the kernel's own symbol table, filled into a fixed 64 KiB block after linking.
- The walk reads only the same stack slot or the kernel image, and only climbs, so the report itself cannot fault or loop.
- When the essential process (today `keeper`) ends, the kernel stops at once with `*** THE SYSTEM HAS STOPPED`, rather than letting the services fall one by one.
- Every kernel message goes through one writer; once the kernel is stopping, the same text also goes onto a red screen (x86_64) prepared at boot and into a crash record in memory.
- The crash record (magic, length, FNV-1a checksum, time) is whole at every moment, survives a warm reset, and is put into the system log by the next boot as `crash` lines at level `crit`.
- The system log is a 256 KiB ring in shared memory: one writer (the kernel) that never waits, one reader (`logd`) that detects overwritten and torn records and says how much it lost; `logd` rebuilds lines, guesses levels, and keeps `/var/log/system.log`; `log` filters by count, level, writer and boot.
- A program that breaks a rule leaves a crash report: what it did, its registers, likely return addresses from its stack, its memory map, and its last 10 lines, in the log and in `/var/log/crashes/`.
- `top` turns cumulative CPU time into a rate by sampling twice; it reads `ProcessEntry`s through the look-only `system` handle.
- Tracing writes lock-free events into a ring per CPU, with a sequence number written last; holding the rings' memory handle is the permission to trace; an unfinished slot is read next time, not counted lost.
- The profiler is the timer's `sample` event, weighted by the time since its CPU's last sample, named by the shared symbol table.
- The debugger is a `DEBUG` right on a process handle and one system call; threads stop at their return to user mode; breakpoints are `int3`/`brk` written into the program's own code copy.
- The gdb stub speaks gdb's remote protocol on COM2 in kernels built with `gdb-stub`, reaching memory by walking page tables by hand.
- `ps` shows each process's handles; the boot tests compare two `ps` tables and accept only the exact shape of a log write in flight.
- `/proc` is a read-only service generating text from the kernel's numbers; `/proc/self` is resolved by libc.
- The benchmarks check that every measurement ran, never how fast, and record their numbers for the journal.

## Glossary

- **Backtrace**: the list of active function calls, innermost first, that led to the current point.
- **Frame pointer**: a register (`rbp`, `x29`) pointing at the current function's saved record of its caller's frame pointer and return address.
- **Unwind tables (DWARF CFI)**: compiler-written tables describing how to find each caller without frame pointers.
- **Symbol table**: a sorted list of function start addresses and names, used to turn an address into a name plus offset.
- **`black_box`**: a function the optimizer must treat as opaque, used to force a real memory read.
- **Fail-stop**: stopping at once, with a reason, on an unrecoverable failure.
- **Essential process**: the process whose end is the system's end (`keeper` today).
- **Last words**: what the kernel prints as it stops, also drawn on a red screen and kept in the crash record.
- **Crash record**: the kernel's last words kept in reserved memory for the next boot to find.
- **Warm reset**: a reboot that does not cut power, leaving RAM contents mostly intact.
- **Checksum / FNV-1a**: a number computed from data to detect corruption; FNV-1a is a simple XOR-then-multiply hash.
- **Ring buffer**: a fixed-size buffer the writer wraps around, overwriting the oldest data when full.
- **Log level**: how bad a log line is: `info`, `warn`, `error`, `crit` here.
- **Log rotation**: turning a full log file into an older copy and starting a new one (`system.log.1`).
- **Crash report**: what the kernel gathers about a program it ends for breaking a rule.
- **Stack scan**: finding likely return addresses by looking for stack words that point into code.
- **CPU time**: how long a process's threads ran on a CPU.
- **CPU%**: CPU time used in an interval divided by the interval, as a percentage of one CPU.
- **Tracing**: recording timestamped events as they happen.
- **Trace point**: a place in the kernel that writes an event when tracing is on.
- **Seqlock-style sequence**: a number written last in a slot so a reader can tell a whole copy from a torn one.
- **Sampling profiler**: a profiler that records where each CPU is at regular moments.
- **Sample weighting**: counting each sample as the time it stands for, not as one.
- **Debugger**: a program that stops another, reads and changes its state, and sets breakpoints.
- **Breakpoint**: an instruction (`int3`, `brk`) written into code to trap there.
- **DPL**: a gate's descriptor privilege level; 3 lets programs raise it with `int`.
- **Trap flag**: the `rflags` bit that makes the CPU stop after one instruction.
- **gdb stub**: code in the debugged machine that speaks gdb's remote serial protocol.
- **Remote serial protocol (RSP)**: gdb's packet protocol, `$data#checksum` with `+`/`-` answers.
- **Handle leak**: handles opened and never closed.
- **Pseudo-filesystem**: a file system whose files are generated on read, like `/proc`.
