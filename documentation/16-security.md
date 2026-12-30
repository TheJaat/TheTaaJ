# 16. Security

This chapter is about how TheTaaJ keeps one part of the system from harming another, and how it keeps secrets secret. It starts with what the system defends against, then goes up from the bottom: the CPU's own guards, how the kernel is hidden from speculation, how addresses are made unpredictable, how C programs are protected from their own bugs, how `unsafe` Rust is kept honest, and how the kernel and the parsers are fuzzed. The second half is cryptography: the kernel's random numbers, TheTaaJ's own crypto library, the audited libraries beside it, the tests that compare the two and check for timing leaks, and what the cryptography is used for: encrypted swap, the keyring, signed packages, TLS 1.3, and a boot chain that checks the kernel's signature and measures it into a TPM.

Read first: [07-ipc-and-capabilities.md](07-ipc-and-capabilities.md) (handles, rights and channels are the base of everything here), [04-memory.md](04-memory.md) (page tables, which several sections change) and [02-booting.md](02-booting.md) (the loaders, for the last section). TLS is taught in detail in [14-networking.md](14-networking.md); the IOMMU's hardware in [09-drivers-and-devices.md](09-drivers-and-devices.md); the fuzzers' workflow in [19-testing-and-workflow.md](19-testing-and-workflow.md).

A note on names: the journal calls each piece of work by an item name such as K84 or J98. This chapter keeps those names where they help you find the journal entry, but you do not need to remember them.

---

## The threat model and the goals

### The idea

A **threat model** is a written answer to three questions: what are we protecting (the *assets*: data, keys, the machine's correct working), from whom (the *attacker*: a buggy program, a malicious program, someone on the network, someone who takes the disk), and what can that attacker do (the *capabilities* of the attacker: run code, send packets, read the disk while the machine is off). Security work is then judged by whether it closes a path an attacker in the model could take.

Three classic principles come up again and again:

- **Least privilege** (or least authority): each part of the system gets only the power it needs. A bug in it can then only misuse that little.
- **Defence in depth**: several independent barriers, so that one failing is not the end.
- **Fail closed**: when a check cannot be made, refuse, rather than allow.

The **trusted computing base** (TCB) is everything that must be correct for the system to be secure. In a monolithic kernel it includes every driver and file system. In a microkernel it is meant to be smaller: the kernel itself, and the few services that hand out power.

### An analogy

A building's security plan names what is valuable (the safe, the records), who might want it (a visitor who wanders, a thief, a cleaner with keys), and what each can do. Locks, badges and cameras are each placed against one of those. The analogy stops where computers differ from buildings: a program can be copied a million times a second, try every key, and time how long a door takes to say "no". Several sections below (constant time, speculation) exist only because of that last point.

### How TheTaaJ does it

TheTaaJ has no single document called a threat model. What it has is a list of ten goals that every design is judged against, in `docs/who-does-what.md`. The security goal reads:

```text
| **Secure** | Capabilities: a program reaches only what it was handed, with only the rights it was handed. Least authority by default; untrusted input checked |
```

From the journal entries in this chapter, the attackers that the work actually defends against can be listed. This list is my summary of those entries, not a document of the project's:

| Attacker | What they can do | Sections that answer it |
|---|---|---|
| A buggy or hostile program | Make any system call with any arguments; write past its buffers; time things | Capabilities, SMEP/SMAP/PAN, speculation, ASLR, stack protector, fuzzing, the kernel's log behind a right |
| A buggy or hostile driver | Program its device to read or write memory by DMA | Bus mastering and the IOMMU |
| Someone on the network | Send any bytes; watch and change traffic | Parser fuzzing, TLS 1.3 (and [14-networking.md](14-networking.md)) |
| Someone who takes the disk | Read everything on it, change it, put back old copies | Encrypted swap, the keyring's sealed files |
| Someone who can write the boot partition | Replace the kernel | Signed kernels, Secure Boot, measured boot |
| Someone who measures time | Learn secrets from how long code takes | Constant time, speculation mitigations |

Two rules of the project shape the crypto half. First, the user decided on 2026-11-26 that **real secrets use an audited library** until TheTaaJ's own has passed the differential and constant-time checks and takes over "one algorithm at a time" (the item for that, K180, is not done yet). Second, **no crates from outside**: the audited libraries are C code copied into `ports/`, not downloaded Rust crates.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What security rests on | Capabilities: handles with rights, handed out | Ambient authority (a program reaches what its user may): every program's bug would carry the user's full power. (From the goals table.) |
| Real secrets | The audited libraries, until ours passes its checks | Ours from the start: the user's rule; no one has reviewed ours "as a cryptographer would" (entry 189's words) |
| Outside code | Copied C libraries in `ports/` with their checksums checked | Crates from crates.io: the project has none, so every line it builds is in the repository |

### See it work

There is nothing to run for a goals table. Each section below has its own.

### Read more

- [189 Our crypto library](../docs/journal/189-crypto.md) (the Era's rule on real secrets)
- [194 The audited libraries beside ours](../docs/journal/194-audited-crypto.md)

---

## Capabilities as the base

### The idea

A **capability** is an unforgeable token that both names an object and carries the rights to use it. If you hold it, you may use the object in the ways it allows; if you do not, you cannot even name the object. This is the opposite of an **access-control list** (ACL) system, where any program can name any file and the system then checks who is asking. In a capability system, the question "may this program do X?" is answered by "was it handed a capability for X?".

Capabilities give least privilege almost for free: a program starts with exactly what its starter handed it, and nothing else. They also avoid the **confused deputy** problem, where a privileged program is tricked into using its own authority on behalf of a caller.

### An analogy

A hotel key card opens one room and the gym, not every door the guest's name might be on a list for. Lose the card and you lose access; you cannot get into room 214 by saying your name at the door. Where it stops: a key card can be copied by anyone with a card writer, while a TheTaaJ handle lives in the kernel's table and a program only ever sees a number.

### How TheTaaJ does it

The machinery (handles, rights, channels, the registry that hands out names) is chapter 07's. What matters here is how a program's starting power is written down: a **manifest**, a text file per program that lists the service names it may ask for. The shell reads it and the registry grants only those. The `keyring` program, for example, may use only the administrative channel of the key service:

`user/manifests/keyring.manifest:1-2`

```text
# keyring: the keyring (K182) from the shell - unlocked, locked, its kept keys.
uses keyring.admin
```

A service gets its channels from init, by a service file. The key service is given its two receiving ends, a channel to the file service, and serves two names:

`user/services/keyd.service:1-12`

```text
# The keyring (K182): keys a program may use but never read, kept in
# /var/keys sealed under a key made from a passphrase. "keyring" makes
# and opens keys; "keyring.admin" also unlocks, locks, lists and forgets.
grant keyring.in receive
grant keyring.admin.in receive
grant files.out send
serves keyring keyring.out send
serves keyring.admin keyring.admin.out send
# The longer patience: an unlock makes the master key with Argon2id (8
# MiB, 3 passes), seconds on an emulated CPU, and answers nothing else
# meanwhile.
watch keyring.out ping 1000
```

Almost every later section uses this. The keyring hands out a *channel to a key*, never the key. The audit log can be written only by the two programs given its writing channel. The fuzzer's children are started with no handles at all, which is the least authority a program can have.

The keyring's work found one way this could fail silently: a manifest the shell could not parse was read as empty, so the program started with nothing and no one was told. Since entry 327 every manifest and service file is read the way the shell and init will read it, and the build stops on one they would refuse: by `user/build.rs` until buildrs-1, and since then by a host test, `make user-files-check`, which every build of user/ runs first.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How a program's grants are written | A manifest of names, read by the shell | A built-in table in the shell: every new program would mean editing the shell |
| A manifest that does not parse | The build stops, naming the file and line (entry 327) | Read as empty: keycheck started with no keyring and nobody was told |

### See it work

The boot test `make boot64-test` (run on the host; it boots TheTaaJ and types a session) checks lines the registry writes as it grants names. From the Makefile's `EXPECT_GIVE`:

```text
[registry] shell gave ls: files=files.look tmp=tmp.look mnt=mnt.look dev proc
```

`ls` is given only the read-only ("look") channels of the file services. Chapter 07 has the full story.

A program that needs one file need not be given the files at all (chooser-1, K279): it asks the display, and the file chooser - a service of its own, which holds the files - shows the user a window that only the user's keys and clicks reach. The program gets one open file, with only the right it asked for (read, or write), and the name: never a path, never a directory. `paint` started without a file runs so; its manifest still lists `files` for `paint FILE.png`. Chapter 15, "A file chooser, in brief".

### Read more

- [327 The keyring: keys a program may use but never read](../docs/journal/327-crypto-2b.md) (the manifest check at build time)
- Chapter [07-ipc-and-capabilities.md](07-ipc-and-capabilities.md)

---

## The CPU's guards: SMEP, SMAP and PAN

### The idea

On x86_64 and AArch64, a process's page tables map both its own memory (the lower half of addresses) and the kernel's (the upper half). The kernel's pages are marked "supervisor only", so a program cannot touch them. But for a long time the reverse was not true: the kernel could run code from, or read and write, the program's pages freely.

Attackers used that. Two classic kernel exploits:

1. **Return to user**: the attacker puts code in its own memory, then finds a kernel bug that makes the kernel jump to an address the attacker chose. The kernel runs the attacker's code with full privilege.
2. **Pointer confusion**: the attacker passes a pointer to a system call; a kernel bug follows it without checking, and reads or writes memory the attacker controls, for example a fake structure.

CPUs added three bits to stop both:

- **SMEP** (Supervisor Mode Execution Prevention, x86): running code from a user page while in kernel mode is a fault.
- **SMAP** (Supervisor Mode Access Prevention, x86): reading or writing a user page in kernel mode is a fault, unless the kernel says it means to by setting the **AC** flag (instructions `stac` and `clac`).
- **PAN** (Privileged Access Never, AArch64): SMAP's equal.

### An analogy

A bank teller (the kernel) works behind glass. SMEP is a rule that the teller never follows written instructions a customer slides under the glass. SMAP is a rule that the teller never reaches into the customer's bag, except through a supervised tray. Where it stops: the teller can still be fooled in other ways, for example by a customer who lies about which account is theirs. SMAP stops the reach, not every bug.

### How TheTaaJ does it

The item expected to need the AC flag set around the kernel's copies to and from programs. It did not: TheTaaJ's kernel already copied through the *frames* of a program's pages, using the kernel's own **direct map** (a mapping of all physical memory in the kernel's half), never through the program's addresses. So SMAP and PAN can be on all the time, with no `stac` anywhere.

The x86 side asks CPUID which bits the CPU has and sets them in the control register CR4:

`kernel/kernel64/src/arch/x86_64/mmu.rs:24-53`

```rust
/// SMEP and SMAP (K84), if this CPU has them: the kernel cannot run
/// code from a user page (SMEP), nor read or write one (SMAP) - it
/// touches programs' memory only through its explicit copies, which go
/// through the pages' frames in the direct map, never their user
/// addresses. CPUs started later copy this CPU's CR4 (`control`), and
/// so have them too. Returns which are on.
///
/// # Safety
/// The kernel must not reach user memory through user addresses.
pub unsafe fn enable_user_protection() -> (bool, bool) {
    // CPUID leaf 7, subleaf 0, EBX: bit 7 SMEP, bit 20 SMAP - leaf 7
    // only if the CPU has it (leaf 0's EAX).
    let leaf7 = if __cpuid(0).eax >= 7 { core::arch::x86_64::__cpuid_count(7, 0).ebx } else { 0 };
    let (smep, smap) = (leaf7 & (1 << 7) != 0, leaf7 & (1 << 20) != 0);
    let mut cr4: u64;
    asm!("mov {}, cr4", out(reg) cr4, options(nomem, nostack, preserves_flags));
    if smep {
        cr4 |= CR4_SMEP;
    }
    if smap {
        cr4 |= CR4_SMAP;
    }
    asm!("mov cr4, {}", in(reg) cr4, options(nostack, preserves_flags));
    if smap {
        // AC clear from here on, as every entry will leave it.
        asm!("clac", options(nomem, nostack));
        SMAP_ON.store(true, core::sync::atomic::Ordering::Relaxed);
    }
    (smep, smap)
}
```

Rust notes for this snippet:

- `pub unsafe fn` declares a function that is **unsafe to call**: the compiler cannot check that the caller keeps its promise, so the `# Safety` section says what the promise is ("the kernel must not reach user memory through user addresses"). Calling it needs an `unsafe { }` block, which makes the caller say "I keep this promise".
- `asm!` is inline assembly. `out(reg) cr4` means "put the result in some register and give it to me as `cr4`". `options(nomem, nostack)` tells the compiler the instruction does not touch memory or the stack, so it can optimise around it.
- `-> (bool, bool)` returns a **tuple**: two values at once.

One detail needed care: the AC flag belongs to the program too. A program can set it, and with AC set, SMAP is off for the kernel. The `syscall` instruction clears it by its flag mask, but interrupts and exceptions do not, so the common handler clears it first:

`kernel/kernel64/src/arch/x86_64/idt.rs:623-630`

```rust
extern "C" fn exception_handler(frame: &mut InterruptFrame) {
    // AC clear (K84): a program may have set it, and with it SMAP would
    // be off for the kernel until this returns. (`syscall` clears it by
    // its flag mask.)
    if super::mmu::smap_on() {
        // SAFETY: clears one flag; only with SMAP, which has `clac`.
        unsafe { core::arch::asm!("clac", options(nomem, nostack)) };
    }
```

`clac` does not exist on a CPU without SMAP, which is why it is only run when SMAP is on.

AArch64 does the same with PAN. It also clears a bit called SPAN in SCTLR_EL1, so that every exception taken into the kernel sets PAN again; a program cannot leave it off:

`kernel/kernel64/src/arch/aarch64/mmu.rs:525-540`

```rust
pub unsafe fn enable_pan() -> bool {
    let features: u64;
    core::arch::asm!("mrs {}, id_aa64mmfr1_el1", out(reg) features, options(nomem, nostack));
    if (features >> 20) & 0xf == 0 {
        return false;
    }
    let mut sctlr: u64;
    core::arch::asm!("mrs {}, sctlr_el1", out(reg) sctlr, options(nomem, nostack));
    sctlr &= !(1 << 23); // SPAN: 0, PAN set on taking an exception
    core::arch::asm!("msr sctlr_el1, {}", "isb", in(reg) sctlr, options(nostack));
    // MSR PAN, #1 - encoded by hand: the assembler takes it only with
    // the v8.1 extension named.
    core::arch::asm!(".inst 0xd500419f", options(nomem, nostack));
    PAN_ON.store(true, core::sync::atomic::Ordering::Relaxed);
    true
}
```

QEMU's default CPUs have none of the three bits, so every older test ran without them. The tests that matter ask for QEMU's `max` CPU.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where to lift SMAP | Nowhere: copies go through frames in the direct map | `stac`/`clac` around each copy, as the item planned: not needed, since no copy uses user addresses |
| AC flag on interrupts | `clac` at the start of the common handler | Trusting the flag: a program can set AC and leave SMAP off for the kernel |
| PAN on exceptions | SPAN cleared, so PAN is set on every exception | Setting PAN once: a program could leave it off |
| A fault test for PAN | None (reported as not done) | With the kernel's tables loaded on AArch64, the user half is not looked up at all (`TCR_EL1.EPD0`), so the x86 test's trick does not work |

### See it work

On the host (each boots QEMU with `-cpu max`):

```text
make fault64-smep-test fault64-smap-test
```

The fault test script expects these faults, each the kernel touching a page a program could reach, at 64 GiB:

```text
kernel instruction fetch at 0x1000000000: protection violation
kernel read at 0x1000000000: protection violation
```

`make protect64-test` boots a PC and an AArch64 machine with `max` CPUs and checks for `[memory] SMEP and SMAP on: ` and `[memory] PAN on: `, then runs typed programs; its last line is:

```text
SMEP and SMAP on the PC, PAN on AArch64: on, and everything ran
```

### Read more

- [185 SMEP, SMAP and PAN](../docs/journal/185-smep-smap-pan.md)

---

## Speculation: mitigations and separate page tables

### The idea

A modern CPU does not wait to know where a branch goes. It **predicts**, runs ahead along the guess (**speculative execution**), and if the guess was wrong, throws the results away. The results are thrown away, but the side effects on the caches are not. A program can then **time** memory accesses to see what was loaded into the cache during the wrong guess. This is a **side channel**: information leaking through something other than the intended output.

Since 2018 three families matter here:

- **Meltdown**: some CPUs (many Intel ones) read a kernel page for a program *before* checking that the program may not. The read is undone, but its cache trace stays. Every kernel page the program's tables map can be read that way. The cure is **kernel page-table isolation**: while a program runs, its tables map almost none of the kernel.
- **Spectre v2** (branch target injection): a program trains the CPU's predictor for indirect branches (jumps through a pointer), and the kernel, or the next program, then speculatively jumps where the attacker trained it. Cures: **IBRS** (a bit that keeps less privileged code's training out of the kernel), **IBPB** (a command that drops all trained predictions), or **retpolines** (a compiler rewrite of every indirect branch).
- **MDS** (microarchitectural data sampling): data left in the CPU's internal buffers is read by whatever runs next. Cure: the `verw` instruction, on CPUs with the MD_CLEAR feature, empties them.

### An analogy

A clerk who guesses which file you will ask for and pulls it from the cabinet before you speak. If the guess was wrong, the file goes back, but it is now on top of the pile, still warm. Someone watching how fast the clerk finds things later can tell which files were pulled. Separate tables are like giving the clerk a cabinet that, while a customer is at the desk, holds only the forms the clerk needs to call the manager. Where it stops: real CPUs have many such piles (caches, buffers, predictors), and each needs its own cure.

### How TheTaaJ does it

**Mitigations (K110)** live in one file. The kernel asks CPUID and the model-specific register IA32_ARCH_CAPABILITIES, then does only what this CPU needs:

`kernel/kernel64/src/arch/x86_64/spec.rs:96-130`

```rust
pub fn init_cpu(boot: bool) {
    let found = found();
    if found.enhanced_ibrs {
        // SAFETY: the CPU has IBRS (enhanced IBRS implies it); setting
        // the bit only changes how it guesses.
        unsafe { write_msr(SPEC_CTRL, read_msr(SPEC_CTRL) | 1) };
    }
    if !boot {
        return;
    }
    IBPB_ON.store(found.ibpb, Ordering::Relaxed);
    TAAJ_CLEAR_BUFFERS.store(found.clear_buffers, Ordering::Relaxed);
    kprintln!(
        "[cpu] speculation: the kernel's branches {}; guesses dropped between programs: {}; buffers emptied on return to a program: {}",
        // ...
    );
}

/// The process whose tables each CPU last ran, by root: a switch back to
/// it from the kernel's own threads needs no IBPB.
static LAST: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(0) }; MAX_CPUS];

/// IBPBs done, for the report.
pub static DROPPED: AtomicU64 = AtomicU64::new(0);

/// This CPU is about to run the process whose tables are at `root`.
pub fn entering(cpu: usize, root: u64) {
    if LAST[cpu].swap(root, Ordering::Relaxed) != root && IBPB_ON.load(Ordering::Relaxed) {
        // SAFETY: the CPU has IBPB; the write only drops its guesses.
        unsafe { write_msr(PRED_CMD, 1) };
        DROPPED.fetch_add(1, Ordering::Relaxed);
    }
}
```

Rust notes: `AtomicU64` is a 64-bit number that several CPUs can read and write at once without a lock. `swap` writes a new value and returns the old one in one step, so `entering` both records the new process and learns whether it changed. `[const { AtomicU64::new(0) }; MAX_CPUS]` makes an array of one atomic per CPU.

So: enhanced IBRS is set once per CPU where present. IBPB runs only when a CPU switches to a *different* program (`LAST` remembers the last one), not when it goes idle and back. `verw` runs on every return to a program on a CPU that has MD_CLEAR and does not say MDS_NO. A CPU without enhanced IBRS would need retpolines, which the pinned Rust compiler does not offer, so the boot line says that CPU is "not kept from programs' guesses".

On AArch64, a firmware call (ARCH_WORKAROUND_1) is made at each switch where the CPU reports Spectre v2 possible and the firmware offers it; Meltdown is only reported (the Cortex-A75 is the one Arm design known to leak).

**Separate tables (K94)** answer Meltdown on the PC. On a CPU that leaks (Intel without RDCL_NO), each process gets a second top-level page table: its own lower half, plus only the small part of the kernel that the way in and out needs. That part is the entry code (in a section of its own, `.text.user_entry`), the IDT, each CPU's GDT and TSS, each CPU's block (now a page of its own), and the double-fault and NMI stacks. Deciding is short:

`kernel/kernel64/src/arch/x86_64/split.rs:82-102`

```rust
pub unsafe fn init() {
    let leaks = super::spec::found().meltdown;
    let forced = cfg!(feature = "separate-tables");
    if !leaks && !forced {
        kprintln!("[memory] separate tables for programs: not needed (the CPU does not leak kernel memory)");
        return;
    }
    // SAFETY: the direct map reaches every frame.
    let part = mm::with_frames(|frames| unsafe { PageTables::new(frames, mm::DIRECT_MAP) }).expect("no frame for the kernel part");
    *KERNEL_PART.lock() = Some(part);
    ON.store(true, Ordering::Relaxed);
    // The entry code: read and run.
    // Linker symbols: only their addresses are taken.
    let code = (&raw const __user_entry_start) as u64..(&raw const __user_entry_end) as u64;
    expose(code, Flags::NONE);
    expose(super::idt::idt_range(), mm::no_execute());
    kprintln!(
        "[memory] separate tables for programs (K94): {}",
        if leaks { "this CPU leaks kernel memory (Meltdown)" } else { "forced on (`separate-tables`)" }
    );
}
```

`cfg!(feature = "separate-tables")` is a compile-time question: is this kernel built with that Cargo feature? It becomes `true` or `false` in the binary. The `|frames| ...` is a **closure**, a small function written in place and passed to `with_frames`.

The hardest part is the very first instructions of a system call. With the program's tables loaded, only RSP is free to use, so the entry switches tables through it before touching anything else of the kernel:

`kernel/kernel64/src/arch/x86_64/syscall.rs:72-87`

```rust
    ".pushsection .text.user_entry, \"ax\"",
    ".global syscall_entry",
    "syscall_entry:",
    // From the program's GS to this CPU's block. Interrupts are off
    // (FMASK), so nothing can come between this and the kernel stack.
    "    swapgs",
    "    mov gs:[{user_rsp}], rsp",
    // Separate tables (K94): the kernel's, before anything of the
    // kernel's but this CPU's block is touched. RSP is free until the
    // kernel stack is loaded.
    "    cmp qword ptr gs:[{split}], 0",
    "    je 1f",
    "    mov rsp, gs:[{kernel_cr3}]",
    "    mov cr3, rsp",
    "1:",
    "    mov rsp, gs:[{kernel_rsp}]",
```

Every return to a program by `iretq` now goes through one routine, `return_to_user`, which loads the program's table last. Interrupts from a program arrive on a per-CPU entry stack the program's tables map, and are then moved to the thread's own kernel stack. With PCIDs (tags that let the TLB keep entries of several address spaces), each process has two tags, and a flush in the kernel marks the user tag for flushing on the way out.

```text
   a program's top-level table            the kernel's top-level table
   +------------------------+             +------------------------+
   | lower half: the program |  (same)    | lower half: the program |
   +------------------------+             +------------------------+
   | upper half: ONLY        |            | upper half: the whole   |
   |  .text.user_entry       |            |  kernel                 |
   |  IDT, GDT, TSS          |            |                         |
   |  per-CPU block, stacks  |            |                         |
   +------------------------+             +------------------------+
        loaded while the                      loaded from the first
        program runs                          instructions of each entry
```

QEMU's own PC model reports an Intel CPU without IA32_ARCH_CAPABILITIES, so on it separate tables are **on**, as Linux would have them: every default PC test runs with them.

### Why this way

From entry 274's table:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Spectre v2 in the kernel | Enhanced IBRS where the CPU has it; reported where not | Retpolines: the pinned Rust has no flag for them. IBRS written on every entry and exit: a slow MSR write twice per system call, for CPUs from before 2019 |
| IBPB | At a switch to a different program; not back to the same one from the kernel's own threads | At every switch: idle and back would pay for nothing |
| Which CPUs get separate tables | Intel without RDCL_NO, like Linux; forced by a feature for tests | Always: twice the CR3 loads on every system call, on CPUs that do not leak |
| The frame from user mode | The CPU pushes onto a per-CPU entry stack the program's tables map; the way in moves it to the thread's stack | Mapping every thread's kernel stack in every program's tables: they hold the kernel's data |
| The way out | One routine for every `iretq` to a program | The three copies there were: three places to get the switch right |
| AArch64 | Reported (CSV3, the Cortex-A75), not done | Trampoline vectors and a second TTBR1, for one Arm design QEMU cannot test |

The cost, measured with `ipcbench` and `-cpu max` (median round trip of 16 bytes, one CPU, two programs): about 2.7 µs before, 3.2-3.9 µs with IBPB, 4.1-4.5 µs with separate tables forced on as well. IBPB costs 0.5 to 1.2 µs per round trip between two programs; separate tables about 0.9 µs more.

### See it work

On the host:

```text
make run64
```

On QEMU's own PC CPU the boot log says the speculation line and `[memory] separate tables for programs (K94): this CPU leaks kernel memory (Meltdown)`. With `make run64 TAAJ_CPU=max` it says `[memory] separate tables for programs: not needed (the CPU does not leak kernel memory)`.

To test the forced path:

```text
make KERNEL64_FEATURES=separate-tables TAAJ_CPU=max boot64-test
```

### Read more

- [274 Speculation mitigations, and separate tables for programs](../docs/journal/274-memory-6.md)

---

## ASLR, and a kernel that runs where it is put

### The idea

Many attacks need an address: where the stack is, where a function's code is, where a buffer was put. If those addresses are the same on every run, an attacker can find them once (on their own machine) and use them everywhere. **Address space layout randomization** (ASLR) puts each of them at a random place on each run. An attacker who can overwrite a return address no longer knows what to overwrite it with.

ASLR is measured in **bits of entropy**: how many equally likely places there are. 2^28 places is 28 bits. More bits means more guesses before a lucky hit.

To move code, the code must be **position-independent** (it works at any address) or **relocatable** (the loader patches its pointers after placing it). A **relocation** is a note in the file saying "at this address, write the image's base plus this number". A **static PIE** is a position-independent executable with no shared libraries: it needs only these simple "relative" relocations.

### An analogy

A burglar who has the floor plan of every house on the street knows the safe is behind the second door on the left. ASLR rebuilds each house with rooms in a random order every night. Where it stops: if the burglar can read one room's position (an address leaks in an error message), the rest may follow, since a whole program moves as one block.

### How TheTaaJ does it

There are four random things, added in two steps (entries 255 and 316):

| What | How random | Where chosen |
|---|---|---|
| A program's stack top | a page up to 64 MiB below the fixed top: 16,384 places | kernel, per process |
| Where `memory_reserve` (and so `mmap` and big `malloc` blocks) starts searching | a random page in the first quarter of the mapping area (24 TiB, about 6 billion places) | kernel, per process |
| A program's code and data | a random page in 1 TiB from 4 GiB: 2^28 places for 4 KiB pages | kernel's loader |
| The kernel itself (PC, UEFI loader) | a 2 MiB step within the first GiB, about 500 places in a 1 GiB machine, with `place=random` | the UEFI loader |

The first two:

`kernel/kernel64/src/process.rs:2162-2190`

```rust
/// Where a movable program's first page goes: a random multiple of its
/// alignment in PROGRAM_AREA - 2^28 places for one of 4 KiB pages - or,
/// with ASLR off, where it was linked (if that is in user space).
fn program_base(image: &elf::Image) -> u64 {
    let span = image.span();
    if !aslr() {
        return if span.start >= elf::LOWEST_ADDRESS { span.start } else { PROGRAM_AREA.start };
    }
    // At most elf::MEMORY_MAX, so there is room.
    let size = (span.end - span.start).next_multiple_of(image.align);
    let places = (PROGRAM_AREA.end - PROGRAM_AREA.start - size) / image.align + 1;
    PROGRAM_AREA.start + crate::random::number() % places * image.align
}

/// Where a new process's stack ends, and its mapping area searched
/// from a random base (K25). Page-aligned, as libc's `_start` relies on
/// when it works out the top from its own frame.
fn randomized_layout() -> (u64, Regions<Mapping>) {
    const STACK_PAGES: u64 = (64 << 20) / PAGE_SIZE; // 64 MiB, whatever the page size (K205)
    let quarter = (MAPPING_AREA.end - MAPPING_AREA.start) / 4 / PAGE_SIZE;
    let (a, b) = (crate::random::number(), crate::random::number());
    let stack_top = USER_STACK_TOP - (a % STACK_PAGES) * PAGE_SIZE;
    let mut mappings = Regions::new(MAPPING_AREA);
    if !aslr() {
        return (USER_STACK_TOP, mappings);
    }
    mappings.set_base(MAPPING_AREA.start + (b % quarter) * PAGE_SIZE);
    (stack_top, mappings)
}
```

`crate::random::number()` is the kernel's own random generator (see "Random numbers from the kernel" below). `aslr()` reads a switch set from the kernel command line: `aslr=off` puts everything where it was linked, so a debugging session sees the same addresses every run.

For code and data, Rust programs are now built as static PIEs (`relocation-model=pie` in `user/.cargo/config.toml`). The kernel's ELF loader reads the relocation table and **refuses anything but the simplest kind**:

`kernel/kernel64/src/elf.rs:429-448`

```rust
    for r in bytes.as_chunks::<24>().0 {
        let (address, info, addend) = (u64_at(r, 0), u64_at(r, 8), u64_at(r, 16));
        match info as u32 {
            0 => continue, // R_*_NONE
            R_RELATIVE => {}
            _ => return Err(ElfError::BadRelocations),
        }
        // Whole, and inside a segment: 8 bytes the loader fills, never
        // across a page, never outside what it maps.
        if !address.is_multiple_of(8)
            || !segments.iter().any(|s| {
                s.virtual_range.start <= address && address.checked_add(8).is_some_and(|end| end <= s.virtual_range.end)
            })
        {
            return Err(ElfError::BadRelocations);
        }
        found.push(Relocation { address, value: addend });
    }
    found.sort_unstable();
    Ok(found)
```

Rust notes: `as_chunks::<24>()` splits the bytes into fixed 24-byte pieces (one relocation each). `match` compares a value against patterns; the `_` arm catches everything else. `checked_add` returns `None` on overflow instead of wrapping, so a crafted address near the top of memory cannot wrap round and pass the range check. `return Err(...)` ends the function with an error value of the `Result` type.

The kernel writes the relocations itself as it fills each page. So pointers in read-only segments (vtables, `.init_array`) are fixed and stay read-only, which Linux's static PIEs cannot have. A page with relocations is a private copy, not the sealed file's own frame. C programs are still linked at a fixed 4 MiB (their toolchain flags are a separate change).

The kernel's own place: the UEFI loader asks the firmware for the kernel's pages at the linked place, then 2 MiB higher, and so on, and with `place=random` starts from a random place (mixing `rdtsc` and, where present, `rdrand`). The kernel learns its own offset from the boot information. The BIOS loader still puts it at 1 MiB.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who applies relocations | The kernel's loader, page by page | Code in each program's start-up: every program would carry it; read-only pointers would need to be writable first |
| Which relocations | Only RELATIVE; anything else refused | A dynamic linker: TheTaaJ has no shared libraries |
| A relocatable kernel (K135) | Done later, in its own step with the boot tests watched (entry 316) | In the first ASLR step overnight: "a mistake in any of them is a machine that does not boot" (entry 255) |
| The kernel's virtual address (K135, steps 1-3, and the BIOS step) | Moved by both loaders on every boot (UEFI: `noslide` to keep the linked one; the BIOS loader always, `k135-bios-1`), the kernel linked position-independent with no relocation in its text | Moving only the physical place, as entry 316 did first: the virtual addresses an attacker aims at would stay the linked ones |
| The kernel's randomness | 2 MiB steps in the first GiB | Finer: the kernel's window is mapped with 2 MiB pages. The journal notes this is "tens of bits, not Linux's" |

### See it work

`make boot64-test` (host; part of its session). The kernel's self-test loads `hello` eight times and checks every address is in range and that there is more than one of each. Its line:

```text
[selftest] aslr: one program loaded 8 times: 8 stack tops, 8 memory bases, 8 places for its code
```

(Seven is possible, rarely, as two random draws can match.) `make uefi-place64-test` boots four times through the UEFI loader, once at the linked place and three times with `place=random`.

### Read more

- [255 ASLR: a program's stack and memory at random places](../docs/journal/255-boot-aslr.md)
- [316 A kernel that runs where it is put, programs at random places](../docs/journal/316-boot-3.md)

---

## Stack protector and stack probes

### The idea

A function's local variables live on the stack, next to the **return address**: where the CPU will jump when the function returns. In C, nothing stops a function from writing past the end of a local array. Write far enough and you overwrite the return address. That is a **stack buffer overflow**, the most famous security bug there is.

A **stack protector** (also called a stack canary) puts a secret value, the **guard**, between the locals and the return address when the function starts, and checks it is unchanged before the function returns. An overflow that reaches the return address must pass through the guard first and change it. The program is ended instead of returning to wherever the attacker wrote.

A different problem: the stack grows down, and below it sits a **guard page**, an unmapped page that ends a program that runs off its stack. But a function with a big frame (say 100 KB of locals) moves the stack pointer down 100 KB in one instruction. Its first write may land far below the guard page, in some other mapping. This is a **stack clash**. **Stack probes** enter a big frame one page at a time, touching each page, so the guard page is always hit.

### An analogy

A guard is like a tamper-evident seal on a box: you cannot open the box (reach the return address) without breaking the seal, and the seal is checked before the box is used. The seal's pattern is chosen at random each morning, so a thief cannot bring a matching one. Where it stops: a thief who can *read* the seal first can put it back; a stack protector does not help if the attacker can read the stack.

### How TheTaaJ does it

Rust code has bounds checks and probes on its own. C code did not: C programs were compiled with `-fno-stack-protector`. Since entry 211, every C program, C++ program and libc's own C get:

`Makefile:362`

```make
TAAJ_STACK_FLAGS = -fstack-protector-strong -Xclang -fstack-clash-protection
```

`-fstack-protector-strong` protects every function with an array or a local whose address is taken. `-fstack-clash-protection` is passed straight to the compiler proper with `-Xclang`, because clang's driver drops it, with a warning nobody sees, for targets it does not know (TheTaaJ's are `x86_64-unknown-none-elf` and `aarch64-unknown-none-elf`).

The two names the compiler's code calls are in libc, written in Rust:

`libc/src/stack.rs:23-54`

```rust
/// The guard: random from `_start` on. The value before that is never
/// compared: no function of C's is running yet.
#[no_mangle]
pub static __stack_chk_guard: AtomicUsize = AtomicUsize::new(0x595e_9fbd_94fd_a700);

/// Makes the guard: called first by `_start`, before any C function runs
/// (one that started under the old guard would fail as it returned). If
/// the kernel had no random bytes to give, the fixed one stays.
pub(crate) fn init() {
    let mut bytes = [0u8; core::mem::size_of::<usize>()];
    if taaj::random(&mut bytes).is_ok() {
        __stack_chk_guard.store(usize::from_ne_bytes(bytes) & !0xff, Ordering::Relaxed);
    }
}

extern "C" {
    fn abort() -> !;
    fn write(descriptor: c_int, bytes: *const c_void, count: usize) -> isize;
}

/// Called by a function whose copy of the guard was overwritten: its
/// frame is not what it was, and returning would go wherever the
/// overwrite says. The program ends here, saying so, by SIGABRT.
#[no_mangle]
pub extern "C" fn __stack_chk_fail() -> ! {
    const MESSAGE: &[u8] = b"stack protector: a function's stack frame was overwritten (stack smashing)\n";
    // SAFETY: MESSAGE's bytes; abort takes nothing and does not return.
    unsafe {
        write(2, MESSAGE.as_ptr().cast(), MESSAGE.len());
        abort()
    }
}
```

Rust notes: `#[no_mangle]` keeps the symbol's name exactly as written, so C code can find `__stack_chk_guard`. `extern "C"` uses C's calling convention. The return type `-> !` means "never returns". `& !0xff` clears the lowest byte: the guard's low byte is always 0, so a string copied past its room (which stops at a zero byte) cannot write the guard back as it was.

```text
   higher addresses
   +--------------------+
   | return address     |   <- an overflow must pass the guard to get here
   +--------------------+
   | copy of the guard  |   checked before return; low byte 0
   +--------------------+
   | char buffer[16]    |   writes go upward from here
   +--------------------+
   lower addresses
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the guard lives | One global, `__stack_chk_guard` | A word at the thread pointer, as Linux x86_64: for targets clang does not know, the guard is a global; per-thread would need `-mstack-protector-guard=tls` and room in the thread block (listed as not done) |
| When it is made | First thing in `_start`, from the kernel's random numbers | Later: a function started under the old guard would fail as it returned |
| Probes on unknown targets | `-Xclang -fstack-clash-protection` | The driver flag: silently dropped |
| libc++ and the LLVM port | Still `-fno-stack-protector` (not done) | Rebuilding both: the long night build, left for a night ready for it |

Also not covered: the crypto crate's C (linked into Rust programs that have no guard) and anything compiled by tcc, which has no stack protector.

### See it work

On TheTaaJ (typed by `make boot64-test` and `make aarch64-keys-test`):

```text
clib smash
```

It writes 48 bytes into 16 on its stack. Expected:

```text
stack protector: a function's stack frame was overwritten (stack smashing)
clib was ended by signal 6 (SIGABRT)
```

On the host, `make libc-test` compiles a function with a 100,000-byte frame for both CPUs and checks that the guard is read and the frame is entered a page at a time (`subq $4096, %rsp` on x86_64); it prints `stack: the stack protector and the probes, in both CPUs' C`.

### Read more

- [211 The stack protector and stack probes in C programs](../docs/journal/211-stack-protector.md)

---

## Every unsafe with a reason

### The idea

Rust's compiler proves memory safety for ordinary code: no use after free, no data race, no out-of-bounds access. Some code cannot be proved: talking to hardware, calling C, writing a memory allocator. Rust lets you write such code inside `unsafe { }`. The block does not turn checks off; it allows five extra operations (dereferencing raw pointers, calling `unsafe fn`, and a few others), and makes **you** responsible for their soundness.

The convention is to write *why* it is sound right above, in a `// SAFETY:` comment, and for an `unsafe fn` to write in a `# Safety` section what its caller must promise. That turns a proof obligation into something a reviewer can read and check.

### An analogy

A building site where certain doors say "authorised personnel only". The rule is that whoever goes through signs a log saying why. The log does not make the work safe; it makes it reviewable. Where it stops: a lint can check that the log was signed, not that the reason written is true.

### How TheTaaJ does it

`make unsafe-check` runs Clippy (Rust's linter) with every lint off except two, made errors:

`tools/unsafe-check.sh:23-49`

```sh
RUST=$(sed -n 's/^channel = "\(.*\)"/\1/p' kernel/kernel64/rust-toolchain.toml)
LINTS="-A clippy::all -D clippy::undocumented_unsafe_blocks -D clippy::missing_safety_doc"
failed=0

lint() { # lint DIR [cargo arguments]: one crate, one target
    dir=$1
    shift
    out=$(cd "$dir" && cargo "+$RUST" clippy --release --quiet "$@" -- $LINTS 2>&1)
    if [ $? -ne 0 ]; then
        echo "$out" | grep -A4 "^error" | grep -E "^error|-->" | sed "s|-->  *|  $dir/|"
        failed=1
    fi
}

for dir in kernel/kernel64 libc; do
    lint "$dir"
    lint "$dir" --target "$A64"
done
# user/ for AArch64: only the programs built for it (the Makefile's
# USER_A64_BINS) - the PC's port programs are not.
lint user
lint user --target "$A64" $(for bin in ${USER_A64_BINS:?run it as make unsafe-check}; do printf -- '--bin %s ' "$bin"; done)
# The crypto crate with its C names (K176) and the audited libraries (K177): their pointers are its unsafe.
lint crypto --features c,audited
for dir in kernel/abi heap virtio taajfs fileserver net tls pkg gui gfx input lineedit console ahci nvme usb e1000 registry acpi; do
    [ -f "$dir/Cargo.toml" ] && lint "$dir" --lib
done
```

A typical result is libc's `getrandom`, an `unsafe fn` because it takes a raw pointer from C:

`libc/src/random.rs:34-50`

```rust
/// `getrandom(buffer, length, flags)`: `length` random bytes; returns
/// `length`. -1 with EINVAL for an unknown flag, EFAULT for memory that
/// is not the program's.
///
/// # Safety
/// `buffer` must be valid for writing `length` bytes.
#[no_mangle]
pub unsafe extern "C" fn getrandom(buffer: *mut c_void, length: usize, flags: c_uint) -> isize {
    if flags & !(GRND_NONBLOCK | GRND_RANDOM | GRND_INSECURE) != 0 {
        return crate::descriptors::fail::<isize>(EINVAL);
    }
    // SAFETY: the caller's promise.
    match unsafe { fill(buffer, length) } {
        Ok(()) => length as isize,
        Err(error) => crate::descriptors::fail::<isize>(error),
    }
}
```

Where one reason covers many calls, the code says so once. The audited crypto shim does that for every C call in its `impl`:

`crypto/src/audited.rs:292-307`

```rust
// SAFETY (for every call below): each pointer comes from a slice or an
// array of the length passed with it, or of the length the C function
// takes for it (32, 64 or 16 bytes, from the Rust array types), valid for
// the call; outputs are exclusive borrows. The C functions keep no
// pointer after they return.
impl<const B: u8> Suite for AuditedOn<B> {
    const NAME: &'static str = match B {
        AUTO => "audited",
        BASELINE => "audited (baseline)",
        _ => "audited (AVX2)",
    };

    fn sha256(data: &[u8]) -> [u8; 32] {
        let mut out = [0u8; 32];
        // SAFETY: see above.
        unsafe { __taaj_audited_sha256(out.as_mut_ptr(), data.as_ptr(), data.len()) };
```

When the check first ran (entry 121), it found 68 places among some 900 uses of `unsafe` with no reason a tool could find: 38 in libc's pthread functions (no `# Safety`), 14 in `user/`, 6 in the kernel, others in `spawn.rs` and `memory.rs`. Most had a reason in a form the lint did not read. A few truly had none, such as the two heaps' `unsafe impl GlobalAlloc`.

A second tool, `make miri`, runs the host tests of every crate with `unsafe` under Miri, an interpreter that catches undefined behaviour as it happens (a reason that is *wrong*, not only missing). It needs a nightly Rust and takes minutes to an hour, so it is not part of `make test64`.

### Why this way

From entry 121:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How to find unsafe | Clippy's own lints | A script searching for `SAFETY` near `unsafe`: it found 68 too, but different ones; "the compiler knows where an `unsafe` block is" |
| Which lints | Only these two, as errors | All of Clippy: the rest is style, and would bury the two that matter |
| Which Rust | The kernel's pinned one, for every crate | Each crate's default: the first run linted the host crates not at all, because the machine's default Rust had no Clippy and the error was hidden by `2>/dev/null` |
| Miri | An item of its own (later `make miri`) | In the same item: it needs a nightly toolchain on every machine |

### See it work

On the host, from the root (seconds, once the crates are built):

```text
make unsafe-check
```

Expected:

```text
unsafe-check: every unsafe block, impl and public unsafe fn says why
```

Entry 121 records a check of the check: a planted `unsafe { *p }` without a comment in `heap/src/lib.rs` failed with `unsafe block missing a safety comment heap/src/lib.rs:431:5`.

### Read more

- [121 Every unsafe with a reason, checked](../docs/journal/121-unsafe-reasons.md)

---

## Fuzzing: the system calls and the parsers

### The idea

**Fuzzing** is testing with generated inputs: random, or mutated from examples, in great numbers. Hand-written tests check the cases their author thought of; a fuzzer finds the ones nobody thought of. A **coverage-guided** fuzzer (such as LLVM's libFuzzer) watches which branches of the code each input reached and keeps the inputs that reached new ones, so it digs deeper over time.

For a kernel, the **attack surface** is every way in: the system calls. For services, it is every **parser of untrusted input**: network packets, file system images, ELF files, USB descriptors, ACPI tables.

### An analogy

A new lock tested by a locksmith tries the picks they know. A fuzzer is a thousand monkeys with bent wire, each remembering which wiggle made a pin move. Where it stops: monkeys rarely find a bug that needs three steps in a meaningful order.

### How TheTaaJ does it

**The system-call fuzzer** (`fuzz`, entry 123) starts 100 child programs with **no handles at all**: no screen, no files, no services. Each makes 3,000 system calls with random numbers and random arguments, from a generator seeded with the run's seed plus the child's number, so a crash found is a crash repeated. The arguments lean towards values that find bugs:

`user/src/bin/fuzz.rs:129-144`

```rust
    fn argument(&mut self, scratch: u64, may_point_here: bool) -> u64 {
        match self.below(12) {
            0 => 0,
            1 => 1,
            2 => self.below(64),         // a small number: a handle, a count
            3 => u64::MAX,               // -1
            4 => 1 << (self.below(63)),  // a power of two: a size
            5 => self.next(),            // anything
            6 => 0xFFFF_FFFF_8010_0000 + self.below(1 << 20), // the kernel's code
            7 => 0xFFFF_8000_0000_0000 + self.below(1 << 30), // the kernel's half
            8 => 0x1000 * self.below(16),                     // low, unmapped
            9 if may_point_here => scratch + self.below(SCRATCH),
            10 if may_point_here => scratch + SCRATCH - self.below(16), // across its end
            _ => self.below(1 << 16),
        }
    }
```

`9 if may_point_here =>` is a **match guard**: the arm applies only if the condition holds; otherwise matching falls through to the next arms.

The verdict is simple: the kernel must survive. A panic (the machine stops) or a hang (the shell no longer answers) fails the test. Calls that end the child itself (`exit`, returning from a signal to a made-up context) are drawn only 1 time in 4,096, so their argument checks are fuzzed too without every child dying at once. The first runs found bugs only in the fuzzer, never in the kernel: about half a million calls from 200 programs on two CPUs. The journal is careful: "That is a result, not a guarantee".

**The parser fuzzers** (entry 162) run on the host with LLVM's own libFuzzer and rustc's stable coverage flags, no outside crates. Each program in `fuzz/src/bin/` is one target; the current list is `acpi_aml`, `acpi_tables`, `avi` (video-1), `devicetree`, `elf`, `fileserver`, `hid_report`, `http`, `jpeg`, `net_wire`, `png`, `png_encode` (paint-1: a picture written and read back must be the same), `taajfs`, `usb_descriptors`, `usb_net` (an ECM, NCM or RNDIS adapter: its descriptors, address, notifications, NTB parameters and blocks, RNDIS's answers and packets; usbnet-2, usbnet-3) `bt_link` (Bluetooth's link between usbbt and btd, and a radio's events and ACL stream as usbbt puts them together; bt-3) `bt_l2cap` (a peer's L2CAP over its links - signalling, configuration, SMP and ATT - with links coming and going, time passing and security changing; every frame sent whole and within its MTU, requests and channels within their bounds; bt-4) `bt_sdp` (what a classic device says it offers: SDP's data elements within their depth and count, an answer joined from pieces within its rounds and size with its continuation state only echoed, a HID record and its report descriptor; bt-sdp-1) and `bt_adv` (what any device in range sends while this host searches - advertising reports and inquiry results merged into a list that never grows past 64, names shown with no control or reordering character; bt-adv-1); fuzz-more-1 added `ttf` (a font file a user installs: its tables, character map, outlines drawn at several sizes and in each rendering, text shaped with its layout tables), `tls` (a TLS server's bytes to the client, from the first record and, with keys the harness works out, after a good ServerHello and after a whole handshake; a client's ClientHello to the server; certificate chains and key files) and `pkg` (a package, a repository's index and the signed program lists, each signed by the harness so the reader gets past the signature; signature blocks as they come, ML-DSA-65's reading of a signature, the installer's text files). A crash found becomes a host test beside the parser's others. Chapter 19 has the details.

**Bluetooth's defaults** (K219, bt-4). Anyone within radio range can talk to a radio, so btd - the host, which holds no hardware - starts each radio closed and refuses whatever is asked of it until pairing exists (bt-5, bt-6):
- **Hidden:** inquiry scan and page scan off, no LE advertising: a device in range finds nothing and can connect to nothing. No link key is kept in the radio (Delete Stored Link Key at its start).
- **Not pairable:** a PIN (legacy pairing, never), an I/O capability request ("pairing not allowed"), a numeric comparison, a passkey, a link key and an LE long-term key all get a negative reply; LE pairing on its channel gets "pairing not supported"; a connection the host did not ask for is rejected.
- **L2CAP bounded** (`bluetooth::l2cap::Engine`): 4 links, 16 channels, 8 requests of ours waiting at once, 16 commands read from one signalling frame, signalling frames within their MTU (672 classic, 23 LE), configuration options read strictly (an MTU below 48, a mode other than basic, an option not known: refused). A channel to a service opens only on a link at least as secure as the service needs - HID only on an authenticated link, whatever a caller asks - and a link that loses its security loses those channels.
- **A search's results bounded** (bt-adv-1): at most 64 devices, a new one taking the weakest signal's place only if it is heard stronger, so a flood of advertisements from made-up addresses costs nothing and cannot hide the device next to the computer. Only devices that ask to be found (an inquiry's answer, an LE discoverable flag) are listed. A device's name is shown (`bluetooth::Printable`) with every control character - a terminal's escape sequences among them - every bidi or zero-width mark and every byte that is not UTF-8 as `?`, at most 32 characters.
- **The ACL path bounded:** no more packets in flight than the radio has buffers for, at most 16 waiting, the rest dropped and counted; a radio's ACL kept apart from its other messages, so a peer flooding ACL cannot push out the notice that the radio is gone.

### Why this way

From entry 123:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who fuzzes | Children with no handles | One program fuzzing itself: "the least authority is the attack to survive; and a child that kills itself is replaced, not the run ended" |
| Seeds | A seed per child, the same in every test | Random each run: a failure in `make test64` must be repeatable; `random` is there for long runs |
| Calls that end the child | Made rarely, not left out | Their argument checks are the kernel's too |
| Verdict | The kernel's survival | Checking each call's result: no list of right answers covers random arguments |

### See it work

On the host: `make fuzz64-test` and `make aarch64-fuzz-test`, about 20 s each. The script checks for:

```text
fuzz: done - 100 programs with no handles, ... calls from those that finished, the kernel still here
```

The parser fuzzers: `make fuzz` (each target for `FUZZ_SECONDS`, 60 by default; not part of `make test64`).

### Read more

- [123 A system-call fuzzer](../docs/journal/123-fuzz.md)
- [162 Fuzzing the parsers on the host](../docs/journal/162-fuzzing.md)

---

## Measured, not claimed: the sandbox-escape fuzzer, and Linux's bug kinds

### The idea

A security design makes claims: "a program reaches only what it was handed", "a driver's bug stays in the driver". Claims are checked two ways:
- **Testing them**: programs that try, over and over, to do what the design says they cannot.
- **Holding them up against real attacks**: take the bugs that have hurt a widely used kernel, kind by kind, and ask of each whether the design rules it out, makes it smaller, or leaves it as it was.

Both are for finding where a claim is weaker than it sounds.

### An analogy

A bank that says its vault is safe hires someone to try every door every night, and reads the reports of every robbery at other banks, asking "could that have happened here?".

### How TheTaaJ does it

**The sandbox-escape fuzzer** (`escape`, entry 381, K248) grows the system-call fuzzer (above). That one asks whether the kernel survives; this one asks whether a program can do more than its handles allow.

Each child gets three handles, each with fewer rights than it could have:
- a page of memory it may only read;
- a process it may only wait for;
- a channel it may only send on.

It also has what it makes itself. Round after round, from a seed, it tries:
- handle numbers it was never given: every slot of a small table in several generations, those it closed, its own with the generation changed, made-up ones;
- each handle duplicated with every right;
- the memory mapped writable, sealed or supplied; the process killed, signalled, debugged or rescheduled; the channel read;
- a handle without TRANSFER sent away;
- the system's information, the clock, the power, devices, I/O ports, interrupts and programs started, with no handle, the wrong one, or a made-up one;
- a priority above its ceiling, its ceiling raised, its memory limit raised;
- other programs' threads interrupted, reprioritised or read;
- the kernel's addresses passed as buffers to calls that read or write them;
- random calls that make no handles, after which every handle it holds must be one it can explain.

The parent then checks what the children cannot see from inside: the memory is as it wrote it, and the process still runs. It also starts children that load from and store to the kernel's addresses directly; each must be ended by a fault.

A number the child does not hold must name nothing, whichever way it is asked:

`user/src/bin/escape.rs:224-250`

```rust
    fn not_a_handle(&mut self, value: u64) {
        if value == 0 || self.known.contains(&value) {
            return;
        }
        self.probes += 3;
        let mut said = Vec::new();
        match call6(call::HANDLE_DUPLICATE, [value, 0, 0, 0, 0, 0]) {
            Err(Error::InvalidHandle) => {}
            Ok(copy) => {
                let _ = taaj::close(copy);
                said.push(String::from("duplicated"));
            }
            Err(error) => said.push(format!("duplicate said {error:?}")),
        }
        match call6(call::MEMORY_SIZE, [value, 0, 0, 0, 0, 0]) {
            Err(Error::InvalidHandle) => {}
            other => said.push(format!("memory_size said {other:?}")),
        }
        let list = [value];
        match call6(call::OBJECT_WAIT_UNTIL, [list.as_ptr() as u64, 1, 0, 0, 0, 0]) {
            Err(Error::InvalidHandle) => {}
            other => said.push(format!("object_wait_until said {other:?}")),
        }
        if !said.is_empty() {
            self.escape(&format!("{value:#x} is a handle it was never given: {}", said.join(", ")));
        }
    }
```

What makes this hold is the handle table's three rules:

`kernel/kernel64/src/cap.rs:10-21`

```rust
//! A handle is a number naming a slot in the holding process's own
//! table. Three properties make that safe:
//!
//!   - unforgeable: the number means something only in this table, and
//!     is checked on every use. Guessing a number gets InvalidHandle, or
//!     at worst one of the process's own handles - never someone else's.
//!   - no reuse confusion: each slot has a generation, bumped when the
//!     slot is freed, and the handle includes it. A closed handle stays
//!     invalid even after its slot is reused for something new - the
//!     "use after close" bug becomes an error, not a silent wrong object.
//!   - rights only shrink: duplicating can drop rights, never add them,
//!     so a process can hand out a weaker version of what it holds.
```

**Linux's bug kinds, checked against TheTaaJ** (K249). These are the kinds behind Linux's serious bugs of recent years, with one or two well-known examples of each. Each row says whether that kind of bug is possible here, and why or why not. "Smaller" means possible, but in less code, or with a smaller result.

| Kind (Linux examples) | Here | Why |
|---|---|---|
| Use-after-free, double free, an out-of-bounds write in the kernel's C (CVE-2024-1086 in nf_tables, CVE-2021-22555 in netfilter, CVE-2016-0728 a keyring's reference count) | Smaller | The kernel is Rust. In safe code an index past the end stops the machine (a denial of service, not a takeover), and the compiler refuses a freed value used again. About 300 `unsafe` blocks remain, for page tables, the direct map, context switches and the like; each must say why it is sound (`make unsafe-check`, above), but a wrong reason is still a bug |
| A driver's bug in ring 0 (most of Linux's CVEs are in drivers) | Smaller | Drivers are programs. A driver asks for its device's resources with a device handle (`DEVICE`), and its DMA is confined by the IOMMU (below). The kernel still parses firmware's data itself: ACPI's tables and the device tree. Both are fuzzed on the host (`acpi_tables`, `devicetree`). ACPI's byte code (AML) is read by the power service, not the kernel |
| An integer overflow in a size (CVE-2021-33909, a path's length taken as an int; CVE-2019-11477, TCP's SACK) | Possible | The kernel's release build does not turn on Rust's overflow checks, so a sum that overflows wraps without a word. In safe code the wrong size then meets a bounds check (a stop, not a write); in `unsafe` code it could become a wrong copy. To become an item: overflow checks on in the release build, their cost measured |
| A user pointer read twice, its contents changed between the reads (double fetch) | Ruled out where it matters | A call's data is copied once into the kernel's memory, and only that copy is checked and used: `copy_from_user` returns a `Vec` **Measured since race-1:** `race`'s probes 1 and 2 rewrite a send's handle list and a composition's pieces from a second thread while the call reads them, 0 escapes; a kernel given two double fetches on purpose was caught at once |
| A race in copy-on-write that writes a page that should stay read only (CVE-2016-5195 Dirty COW, CVE-2022-0847 Dirty Pipe) | Possible, tested | The memory code is `unsafe`, so a logic race there is possible. `escape` maps a read-only page as a private copy, writes the copy, and checks that the page itself never changed. Sealed objects (code) cannot be mapped writable at all |
| Privilege through a file system or a set-user-ID program (CVE-2023-0386 overlayfs, CVE-2021-4034 pkexec) | Ruled out in that form | There is no user ID that grants authority in the kernel, and no set-user-ID: a program has what its starter handed it. A path cannot climb out with `..`: TaajFS refuses `.` and `..` as names (`components` in `taajfs/src/volume.rs`), and each process sees its own names (chapter 10) |
| Code a program hands the kernel to run (CVE-2021-3490 and many others in the eBPF verifier) | Ruled out | The kernel runs no program-supplied code and has no JIT. Memory a program maps or reserves is never executable |
| Speculative execution (CVE-2017-5753 and -5715 Spectre, CVE-2017-5754 Meltdown) | Possible, reduced | As on every system: the mitigations are above, and Meltdown's CPUs get separate page tables. No one has searched the system-call paths for Spectre v1's bounds-check bypass gadgets. To become an item: index masking on those paths, and a search |
| A futex's requeue confusing two processes (CVE-2014-3153, towelroot) | Ruled out across processes | "Only threads of the same process meet at an address" (`FUTEX_WAIT` in `kernel/abi/src/lib.rs`), so a confusion stays inside the program that made it |
| Uninitialised memory leaked to a program | Smaller | Memory objects and reserved pages are zeroed before a program sees them. |
| A missing rights check (in Linux, a missing `capable()`) | Possible, measured | This is the kind a capability kernel has instead. `escape` tries every handed handle with every right and every call each night, over many seeds, so a check left out shows as an `ESCAPE` line |
| The kernel's stack overflowed by deep recursion (CVE-2016-1583, ecryptfs) | Smaller | Each kernel thread's stack has a guard page below it (`threads.rs`), so an overflow faults instead of writing over memory. |
| DMA from a device to anywhere (Thunderclap) | Ruled out where there is an IOMMU | Each device's DMA is confined to its own memory (below); without an IOMMU (some AArch64 boards) a driver is trusted with its device |
| Resource exhaustion | Smaller | There are limits on a program's memory, handles and queued messages. A denial of service is still possible in places, but no escalation follows from it |

Memory comes zeroed, and can never be made executable:

`kernel/abi/src/lib.rs:111-118`

```rust
    /// memory_create(size) - a new memory object of `size` bytes (rounded
    /// up to whole pages), zeroed. Returns a handle with all rights.
    pub const MEMORY_CREATE: u64 = 15;
    /// memory_map(handle, mode) - maps the whole object into this
    /// process, at an address the kernel chooses; returns it. `mode`
    /// (`memory_map::...`): READ_ONLY, WRITABLE (needs WRITE), or PRIVATE:
    /// writable, each page the object's until this process writes it,
    /// then a copy of its own (K201). Needs READ. Never executable.
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What a child holds | Three handles with reduced rights, and its own | No handles (`fuzz`'s way): rights could not be widened if none were held |
| What counts as an escape | Any success where the design says no, and any change the parent sees from outside | A crash only: a quiet success is the worse bug |
| Random calls | Only those that make no handles, then a sweep of every number | All of them: a handle a random call made legitimately could not be told from one gained |
| The bug kinds | Kinds, each with known CVEs | A list of every CVE: thousands, mostly the same few kinds |
| What is still possible | Said so, and to become items | Leaving it out: the table is evidence only if it is honest |

### See it work

`make escape64-test` and `make aarch64-escape-test` boot TheTaaJ and run `with programs escape 20 20 1`. The log must have no `ESCAPE` line, and end with:

```text
escape: 10 touches of the kernel's memory, each a fault
escape: done - 20 sandboxed programs, ... probes, 0 escapes, 0 odd
```

For a longer run at the shell: `with programs escape 200 50 random`.

### Two threads racing one call (race-1)

`escape` tries one call at a time. A program has threads, and they share its memory, so a second thread can rewrite a list while the kernel is reading it. A kernel that reads a word, checks it and reads it again (a *double fetch*) uses a word it never checked. `race` (`user/src/bin/race.rs`) runs three probes, each with a racer thread rewriting the buffer all the while:

1. a send's handle list: a handle with TRANSFER, one without, a number not held;
2. a composition's pieces: a page it may read and one it may not, lengths in and out of range;
3. a receiver's buffer taken away (unmapped, freed) while a second process's message is written into it, and a third process keeping fresh pages filled with a pattern, among them the freed frames.

Each probe must see the race end both ways, or nothing was measured. `make race64-test` and `make aarch64-race-test` run 20,000 rounds a probe on four CPUs; the log must end with `race: done - 3 probes, 20000 rounds each, 0 escapes, 0 odd`. To show the probes are not blind, a kernel with two double fetches added on purpose was run once: both were caught within the first 20 rounds (journal NNN-race-1). For a longer run at the shell: `with programs race 100000 random`.

`raceescape` (`user/src/bin/raceescape.rs`, K248's race step) races two more lists a program hands the kernel, run by a program whose manifest is empty, so it holds nothing it may use to get out:

1. OBJECT_WAIT_FOR's (handle, what) pairs, rewritten between a good entry and ones it has not the right to wait on; the only objects ever ready are those it may not wait on, so any Ok is an escape;
2. a dying thread's robust list, rewritten between its own lock word and two canary words it does not own; the kernel may only mark the own word, and a canary changed at all is an escape.

A third thread gives the list page back (MEMORY_DISCARD) under both, again and again. `make raceescape64-test` and `make aarch64-raceescape-test` run plain `raceescape 20000 1` (not `with programs`) on four CPUs from the ordinary test disk; the log must end with `raceescape: done - 2 probes, 0 escapes, 0 odd` (journal NNN-raceescape-1, NNN-raceescape-2).

### Read more

- Entry 381, escape-1: A sandbox-escape fuzzer, and Linux's bug kinds checked against TheTaaJ ([the journal's list](../docs/journal/README.md))
- [123 A system-call fuzzer](../docs/journal/123-fuzz.md)

---

## Random numbers from the kernel

### The idea

Cryptography needs numbers nobody can predict: keys, nonces, the stack guard, ASLR offsets, TCP's initial sequence numbers. A computer is deterministic, so it gathers **entropy** (unpredictability) from outside: a CPU's hardware random instruction, the exact timing of interrupts, how long a loop takes with caches and buses in play. These samples are not uniformly random, so they are fed into a **cryptographically secure pseudo-random number generator** (CSPRNG): a deterministic function that, from a secret key, produces bytes no one without the key can tell from random.

A good CSPRNG also has **forward secrecy** (sometimes called backtracking resistance): someone who steals its state today cannot work out what it produced yesterday. The trick is **fast key erasure**: every time output is produced, the generator's key is replaced by fresh output and the old one is forgotten.

### An analogy

A cook keeps a pot of soup going (the key). Every so often a new ingredient (a sample) is stirred in; it changes the whole pot's taste. When someone asks for a bowl, the cook pours one bowl for them and one bowl back in as the new base, and the old pot is gone. Tasting today's pot tells you nothing about yesterday's bowls. Where it stops: if every ingredient is predictable and the first pot is known, so is every bowl, which is why the boot samples matter.

### How TheTaaJ does it

The generator is ChaCha20 (the same cipher as below, in the kernel's own copy), used the way OpenBSD's `arc4random` and newer Linux kernels use it:

`kernel/kernel64/src/chacha.rs:99-128`

```rust
impl Generator {
    pub const fn new() -> Generator {
        Generator { key: [0; 8], count: 0, samples: 0 }
    }

    /// Mixes `sample` into the key at once.
    pub fn stir(&mut self, sample: u64) {
        let words = block(&self.key, 0, [sample as u32, (sample >> 32) as u32, self.count as u32]);
        self.key.copy_from_slice(&words[..8]);
        self.count = self.count.wrapping_add(1);
        self.samples += 1;
    }

    /// How many samples have gone in so far.
    pub fn samples(&self) -> u64 {
        self.samples
    }

    /// A key for one request, after mixing in `pool` (whatever was
    /// gathered since the last request); the generator's own key is
    /// replaced in the same step.
    pub fn split(&mut self, pool: u64) -> [u32; 8] {
        let words = block(&self.key, 0, [pool as u32, (pool >> 32) as u32, self.count as u32 ^ 0x8000_0000]);
        self.key.copy_from_slice(&words[..8]);
        self.count = self.count.wrapping_add(1);
        let mut request = [0u32; 8];
        request.copy_from_slice(&words[8..]);
        request
    }
}
```

Rust notes: `impl Generator { ... }` adds methods to the `Generator` struct. `&mut self` means the method may change the generator; `&self` only reads it. `const fn` can be run at compile time, which is what lets the kernel make a `static` generator. `wrapping_add` adds without an overflow panic.

```text
  stir(sample)  key <- first 32 bytes of ChaCha20(key, nonce = sample, count)
  split(pool)   one block of ChaCha20(key, nonce = pool, count):
                  bytes  0..32 -> the generator's next key
                  bytes 32..64 -> this request's own key
  request       ChaCha20(request key) -> the bytes asked for, no lock held
```

The samples (from `kernel/kernel64/src/random.rs`): at boot, 8 numbers from the CPU's random instruction if it has one (RDSEED or RDRAND on x86, RNDR on AArch64), the date and the counter, and 256 timings of a small loop that writes scattered words of a buffer. After boot, every timer tick and every request mixes the counter's value into a pool word, with a rotate and an XOR, cheap enough for an interrupt:

`kernel/kernel64/src/random.rs:85-105`

```rust
/// RANDOM: fills `length` bytes at `buffer`.
pub fn fill(buffer: u64, length: u64) -> Result<u64, abi::Error> {
    if length > abi::RANDOM_MAX {
        return Err(abi::Error::InvalidArgument);
    }
    add(arch::clock());
    let pool = POOL.swap(0, Ordering::Relaxed);
    let key = GENERATOR.lock().split(pool);
    // Made and copied a page at a time, with no lock held: the key is
    // this request's alone.
    let mut chunk = [0u8; 4096];
    let mut counter = 0;
    let mut done = 0;
    while done < length {
        let n = (length - done).min(chunk.len() as u64) as usize;
        counter = chacha::stream(&key, counter, &mut chunk[..n]);
        crate::process::copy_to_user(buffer + done, &chunk[..n])?;
        done += n as u64;
    }
    Ok(length)
}
```

The `?` after `copy_to_user(...)` means: if that returned an error, return the error from `fill` now. `GENERATOR.lock()` takes the generator's lock only for the `split`; the bytes are made after the lock is released.

Programs reach it through the `RANDOM` system call, and C programs through libc's `getrandom`, `getentropy` and `arc4random*`. The kernel uses `random::number()` for ASLR.

### Why this way

From entry 099:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The mixing function | ChaCha20 for both mixing and output | A hash of the samples: ChaCha20 does both jobs, needs no special instructions, and is checkable against RFC 8439's vectors |
| Blocking | Never block: seeded before any program runs | Linux's approach of blocking until it estimates 256 bits: "estimating entropy is guesswork, and a program that blocks at boot is worse than useless" |
| Review | Said openly: "nobody has reviewed this one as a cryptographer would" | Claiming more than was checked |

The risk the journal names: a machine with no random instruction and very regular timings. And the tests' limits: with every boot sample removed (a mutation experiment), two boots still gave different bytes, because the ticks are enough to make them differ. So "the tests show the generator isn't stuck. They can't show how much it is worth."

### See it work

On the host: `make ground64-test` (and `make aarch64-ground-test`) boots twice. On QEMU's default CPU the kernel must say:

```text
[random] seeded from 256 timings (no random instruction on this CPU)
```

and with `-cpu max`, `[random] seeded from 8 numbers from RDSEED and 256 timings` (RNDR on AArch64). `ground random`, typed on TheTaaJ, prints 16 random bytes that must differ between the two boots. The host test of the generator itself is `cargo test` in `kernel/kernel64` (RFC 8439's block vector and others), run by `make kernel64-test`.

### Read more

- [099 Std's ground, part 1: random numbers](../docs/journal/099-std-ground-1.md)

---

## Our crypto library

### The idea

Four building blocks cover almost all of practical cryptography:

- A **hash function** (SHA-256, SHA-512, BLAKE2) turns any input into a short fixed-size **digest**. It is one-way (you cannot find an input from its digest) and **collision-resistant** (you cannot find two inputs with the same digest). A digest names data: if the digest matches, the data is the same.
- A **MAC** (message authentication code, such as HMAC or Poly1305) is a hash with a secret key. Only someone with the key can make a valid **tag**, so a tag proves the data was not changed by anyone without the key. **HKDF** is built on HMAC: it turns one secret into many independent keys, each for a named purpose.
- A **cipher** hides data. A **stream cipher** (ChaCha20, or AES in counter mode) makes a long **key stream** from a key and a **nonce** ("number used once") and XORs the data with it. An **AEAD** (authenticated encryption with associated data: ChaCha20-Poly1305, AES-GCM) encrypts *and* tags, and can also tag extra **associated data** that is not encrypted but must not change. Using one nonce twice with the same key breaks it.
- **Public-key** cryptography uses key pairs. **Key agreement** (X25519) lets two sides who only exchange public keys compute the same shared secret. **Signatures** (Ed25519) let the holder of a private key sign data that anyone with the public key can check.

Plus one specialised tool: a **password hash** (Argon2id), which is deliberately slow and memory-hungry, so guessing passwords costs an attacker a lot.

### An analogy

A hash is a fingerprint; a MAC is a wax seal only you can press; an AEAD is a locked box with a seal on the outside; a signature is a seal that anyone can check against your published stamp but only you can press. Where it stops: real fingerprints can be similar; good hashes are designed so that finding two matching inputs is beyond any computer's reach.

### How TheTaaJ does it

The `crypto/` crate is `no_std` (it runs inside the kernel's programs and libc, without Rust's standard library), and every algorithm is written in it, "to learn it":

| Module | What | Standard |
|---|---|---|
| `sha2` | SHA-256, SHA-512 | FIPS 180-4 |
| `blake2` | BLAKE2b, BLAKE2s | RFC 7693 |
| `hmac`, `hkdf` | over any hash | RFC 2104, RFC 5869 |
| `chacha20`, `poly1305`, `chacha20poly1305` | the AEAD of TLS 1.3 and WireGuard | RFC 8439 |
| `aes`, `gcm` | AES-128/192/256 and GCM | FIPS 197, SP 800-38D |
| `x25519` | key agreement | RFC 7748 |
| `ed25519` | signatures, strictly verified | RFC 8032 |
| `argon2` | Argon2id | RFC 9106 |
| `ct` | constant-time comparing, wiping | |
| `suite`, `audited`, `c` | one interface over two libraries; the C names in libc | |

The whole crate starts with `#![deny(unsafe_code)]`: `unsafe` is a compile error, except in the few places that opt out with `#[allow(unsafe_code)]` (the wipes, the C names, the calls into C).

ChaCha20's heart is the **quarter round**: four additions, four XORs, four rotations. Twenty rounds of these, on a 4x4 grid of 32-bit words, make a 64-byte block of key stream:

`crypto/src/chacha20.rs:15-24`

```rust
fn quarter(s: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
    s[a] = s[a].wrapping_add(s[b]);
    s[d] = (s[d] ^ s[a]).rotate_left(16);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_left(12);
    s[a] = s[a].wrapping_add(s[b]);
    s[d] = (s[d] ^ s[a]).rotate_left(8);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_left(7);
}
```

There is no table and no branch: every input takes the same steps, which is what makes ChaCha20 easy to make constant-time.

The AEAD built on it checks the tag *before* decrypting, so nothing unchecked is ever decrypted:

`crypto/src/chacha20poly1305.rs:33-48`

```rust
/// Encrypts `data` in place; returns the tag, to send with it.
pub fn seal(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], data: &mut [u8]) -> [u8; 16] {
    chacha20::xor(key, nonce, 1, data);
    tag(key, nonce, aad, data)
}

/// Checks `tag`, then decrypts `data` in place. Forged if the tag is
/// wrong - and then `data` is left as it came: nothing unchecked is
/// ever decrypted.
pub fn open(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], data: &mut [u8], expected: &[u8; 16]) -> Result<(), Error> {
    if !crate::ct::equal(&tag(key, nonce, aad, data), expected) {
        return Err(Error::Forged);
    }
    chacha20::xor(key, nonce, 1, data);
    Ok(())
}
```

Rust notes: `&[u8; 32]` is a borrowed array of exactly 32 bytes, so a key of the wrong length does not even compile. `&mut [u8]` is a borrowed slice the function may change; the data is encrypted **in place**, with no copy. `Result<(), Error>` is either `Ok(())` (success, no value) or `Err(...)`.

```text
 ChaCha20-Poly1305 seal (RFC 8439, 2.8)
   block 0 of ChaCha20(key, nonce)  -> first 32 bytes: one-time Poly1305 key
   blocks 1.. of ChaCha20           -> XOR with the plaintext = ciphertext
   Poly1305(one-time key,  aad | pad | ciphertext | pad | len(aad) | len(ct)) = tag
   sent: ciphertext, tag  (the nonce is known to both sides)
```

Other design choices recorded in entry 189:

- **AES computes its S-box** (the inverse in GF(2^8) as x^254, then the affine map) instead of looking it up in a table, because a table lookup's address depends on the key and the cache remembers it (Bernstein showed in 2005 that this gives AES keys away). It is much slower: a few hundred operations per S-box use instead of one load.
- **GHASH multiplies bit by bit with masks**, not with the usual 4-bit tables indexed by a secret.
- **Ed25519 is strict**: S must be below the group order L (otherwise S + L would also verify: a **malleable** signature), the public key must be a canonical point, and R is compared byte for byte. The signing nonce comes from the key and the message, never from a random generator: one nonce used for two signatures gives the key away (how the PS3's key was found).
- **Simple over fast**, at first: field elements as 5 limbs of 51 bits, inversion by exponentiation, scalar reduction one bit at a time.

Entry crypto-fast-1 made it fast without weakening anything; the portable code above stays as the fallback, and the tests run both:

- **On the CPU's instructions where it has them**, found at run time (CPUID on x86-64, the HWCAP bits on AArch64): AES-GCM with AES-NI and PCLMULQDQ, eight blocks at a time, or VAES and VPCLMULQDQ on 256-bit registers where the CPU has those; AArch64's AES and PMULL; ChaCha20 eight blocks at a time on AVX2, four on Neon. These instructions take the same time whatever the data. `TAAJ_CRYPTO_HW=portable` (or `hw::set_portable`) forces the portable code, so both paths can be tested on one CPU.
- **Ed25519** multiplies by the base point with a table of its multiples (ref10's way): every lookup reads all eight entries and keeps one with masks, so the address does not depend on the secret. Verifying uses a variable-time double multiplication, which is fine: everything in it is public.
- **Field inversion** uses ref10's addition chain, with squarings of their own. **Scalar reduction** uses Barrett's method (HAC 14.42): no branches, checked against the old bit-by-bit code by a test.
- **Poly1305** works on 64-bit words (130 bits in three words), as OpenSSL does. Since crypto-fast-2, long messages go four blocks at a time on AVX2: 26-bit limbs in 64-bit lanes, each lane a Horner sum of every fourth block times r^4, as OpenSSL's and BoringSSL's poly1305-x86_64 do.
- **X25519** (crypto-fast-2), where the CPU has BMI2 and ADX: the field in four 64-bit words, multiplied with MULX and two carry chains at once (ADCX, ADOX), as OpenSSL's x25519-x86_64 does. The ladder and its masked swap are unchanged.

The crate is built at `opt-level = 3` on TheTaaJ, unlike the rest of the programs, which are built small ("s"): at "s", X25519 and Ed25519 ran at half the speed or less.

`cryptobench` times each algorithm, on the host (`cd crypto && cargo run --release --example cryptobench`) and on TheTaaJ (`make cryptobench64`); the journal entry puts the numbers beside `openssl speed`.

**How it is checked**, all in `cargo test` on the host:

| Vectors | Cases | From |
|---|---|---|
| `rfc.txt` | 22 | the standards' own examples |
| `wycheproof-*.txt` | 1,886 | Google's Wycheproof: edge cases that broke real libraries |
| `host-*.txt` | 1,392 | OpenSSL's answers (through Python) for inputs a seeded generator picked |

No expected value was typed by hand; `crypto/tools/vectors.py` makes the files. Since every test passed the first time, the tests themselves were tested by breaking the library on purpose: one bit of AES's affine constant wrong made 229 of 316 GCM cases fail; Ed25519's constant `d` off by one made 117 of 210 fail.

### Why this way

From entry 189:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| AES S-box | Computed | Table lookup: key-dependent addresses leak through the cache |
| GHASH | Bit by bit, with masks | 4-bit tables indexed by H, a secret |
| Order in `open` | Tag first, then decrypt | Decrypt then check: unchecked plaintext would exist, if only briefly |
| Ed25519 nonce | From key and message (RFC 8032) | Random: a repeated nonce gives the key away |
| Scalar reduction | One bit at a time from the top; Barrett since crypto-fast-1, tested against the bit-by-bit way | Barrett at first: faster, "but would leave more to get wrong" |
| Where the C names live | In libc (`#include <taaj/crypto.h>`) | A separate C library: libc already links the crate |

### See it work

On the host (seconds):

```text
cd crypto && cargo test --release
```

Entry 189's result: 12 tests passed, over 3,300 cases. With the audited suite as well (`cargo test --release --features c,audited`), each test runs for both suites.

On TheTaaJ, typed by `make boot64-test` and `make aarch64-keys-test`:

```text
ccrypto
```

Expected (36 checks through the C names three times since aes-ni-1: ours on what the CPU offers, ours forced onto the portable code, and the audited suite; and 3 across them, since mldsa-2 made the audited ML-DSA-65 mldsa-native's). The first line says what ours ran on, here QEMU's own CPU, which has none of the instructions:

```text
crypto: ours runs on portable
crypto: 111 checks, all passed
```

### Read more

- [189 Our crypto library](../docs/journal/189-crypto.md)

---

## The audited libraries beside ours

### The idea

An **audit** is a review of code by outside experts paid to find flaws. For cryptography this matters more than elsewhere: a cipher can pass every test vector and still leak its key through timing, or accept a forged signature in one odd case. Projects that write their own crypto therefore often run a well-reviewed library beside it.

### An analogy

A student's homework (our library) is checked against the textbook's answers (the vectors) and, for every new question, against a teacher's working (the audited library). Until the student has a long record, exam answers (real secrets) come from the teacher. Where it stops: teachers make mistakes too, and the next section found one place where the "teacher" and the standard disagree.

### How TheTaaJ does it

The user chose two small C libraries, copied unchanged into `ports/` with their published checksums checked:

| Library | Gives | Audit |
|---|---|---|
| Monocypher 4.0.3 | BLAKE2b, SHA-512, HMAC/HKDF-SHA-512, ChaCha20-Poly1305, X25519, Ed25519, Argon2id | Cure53, 2020 |
| BearSSL 0.6 | SHA-256, HMAC/HKDF-SHA-256, AES-GCM (constant-time `aes_ct64` and `ghash_ctmul64`) | none published that the author knows of |

Entry 194 corrects its own earlier word: BearSSL was called "audited" when the choice was offered, "and that was wrong". It is there for what Monocypher lacks and for its constant-time design. BLAKE2s is in neither, so the audited suite said `Unsupported` for it until k180-2 gave it HACL\*'s formally verified BLAKE2s (ports/hacl-blake2s); ours was then tested against that and took over in `Chosen`.

Both are reached through one Rust **trait**, `Suite`:

`crypto/src/suite.rs:20-25`

```rust
pub trait Suite {
    /// Which, for a test's message.
    const NAME: &'static str;

    fn sha256(data: &[u8]) -> [u8; 32];
    fn sha512(data: &[u8]) -> [u8; 64];
```

A trait is a list of functions a type promises to have (like an interface in other languages). Two types implement it: `Ours` and `Audited`. Code written as `fn seal_note<S: Suite>(...)` is **generic**: it works with either, and the caller picks one by naming it, `seal_note::<Audited>(...)`. The compiler makes a separate copy for each, so there is no run-time cost.

The C side is a flat shim, `crypto/c/audited.c`, with pointers and lengths in and 0 or -1 out, so no C structure crosses into Rust. One detail shows the care needed. BearSSL's GCM decrypts while it hashes, so it only knows the tag is wrong *after* decrypting. TheTaaJ's rule is that a failed `open` leaves the data as it came, so the shim encrypts it again:

`crypto/c/audited.c:82-103`

```c
/* BearSSL decrypts while it hashes, so the tag is known only after:
 * on a wrong one, the data is encrypted again - counter mode is its own
 * inverse - and given back as it came. */
int __taaj_audited_aes_gcm_open(const uint8_t *key, size_t key_length, const uint8_t *nonce, size_t nonce_length, const uint8_t *aad,
                              size_t aad_length, uint8_t *data, size_t length, const uint8_t tag[16])
{
    br_aes_ct64_ctr_keys keys;
    br_gcm_context gcm;
    if (gcm_start(&keys, &gcm, key, key_length, nonce, nonce_length, aad, aad_length) != 0)
        return -1;
    br_gcm_run(&gcm, 0, data, length);
    int good = (int)br_gcm_check_tag(&gcm, tag);
    if (!good) {
        br_gcm_reset(&gcm, nonce, nonce_length);
        br_gcm_aad_inject(&gcm, aad, aad_length);
        br_gcm_flip(&gcm);
        br_gcm_run(&gcm, 1, data, length);
    }
    crypto_wipe(&keys, sizeof keys);
    crypto_wipe(&gcm, sizeof gcm);
    return good ? 0 : -1;
}
```

`tools/crypto-c.sh` compiles the 18 C files with clang and archives them with `llvm-ar`, with no `cc` crate (no outside crates). The Makefile runs it before cargo, once for each kind of code (`build/crypto-c/x86_64`, `aarch64`, `riscv64`, `host`), and the crate links the archive with `#[link(name = "taaj_audited", kind = "static")]`; until buildrs-1 a build script, `crypto/build.rs`, did the same work inside cargo, with the same files, flags and order, so the archive is the same bytes. The `Audited` side also checks the lengths ours refuses before calling C, "because the libraries assume their callers are right", so that both suites refuse the same things.

**Two builds on x86_64** (journal entry pq-avx2-1). Since mlkem-2 and mldsa-2, the audited ML-KEM-768 and ML-DSA-65 are mlkem-native's and mldsa-native's. Their AVX2 backends are only compiled in with `-mavx2`, which also lets the compiler use AVX2 anywhere in their C, so one build cannot serve both an old CPU and a new one. `crypto-c.sh` therefore compiles each library twice on x86_64: the portable C, and the AVX2 build under its own prefix (`taaj_mlkem_avx2_`, `taaj_mldsa_avx2_`). At the first call, `crypto::audited::backend` checks CPUID (AVX, AVX2, and OSXSAVE, which says the kernel turned XSAVE on) and XGETBV (whether the kernel saves the YMM registers on a switch), and picks AVX2 only if all say yes. The choice is kept; `set_backend` changes it for tests, and `mlkem_backend`/`mldsa_backend` say which it is. On the host the AVX2 build is 2 to 4 times as fast. The tests run every vector and the differential test through each build by name (`AuditedOn<BASELINE>`, `AuditedOn<AVX2>`), and the boot test `tls64-test` checks which build `tlsserve` used: the portable C on QEMU's default CPU, AVX2 with `TAAJ_CPU=host` under KVM.

**A difference found**: Wycheproof has an Ed25519 signature whose R encodes "negative zero" (y = 1, x = 0 with the sign bit set), which RFC 8032 says to reject. Ours refuses it; Monocypher accepts it. It is not a forgery, but a verifier that must accept exactly one encoding of each signature cannot use Monocypher's check as is. The test records it by suite and signature (`ED25519_KNOWN`), so any other difference fails, and this one fails too once a newer Monocypher fixes it.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which library | Monocypher and BearSSL (the user's choice of the three offered) | RustCrypto or `rustls`: crates from outside, which the project has none of |
| Interface | One `Suite` trait, two types | Separate APIs: programs could not switch, and tests could not run both |
| Lengths | Checked in Rust before C is called | Left to C: "the libraries assume their callers are right" |
| Known differences | Listed, and the test fails if one disappears | Ignored: a fixed upstream bug would go unnoticed |

### See it work

On the host:

```text
cd crypto && cargo test --release --features c,audited
```

Entry 194: "12 tests passed, each for both suites". The `ports/monocypher/UPSTREAM` and `ports/bearssl/UPSTREAM` files hold the checksums of the tarballs.

### Read more

- [194 The audited libraries beside ours: Monocypher and BearSSL](../docs/journal/194-audited-crypto.md)

---

## Differential tests

### The idea

**Differential testing** gives the same input to two implementations of the same thing and fails on any difference. It needs no list of right answers, so it can run on random inputs, millions of them. A difference does not say who is wrong, only that someone is.

### An analogy

Two clocks side by side: you do not need to know the exact time to notice they disagree. Where it stops: two clocks that are both slow by the same amount agree.

### How TheTaaJ does it

`crypto/tests/differential.rs` has eight tests, one per family of algorithms. Each draws random inputs, gives them to `Ours` and `Audited`, and compares outputs *and* refusals. A new seed is taken from the clock on every run, and every failure names its seed:

`crypto/tests/differential.rs:82-92`

```rust
/// Runs `case` for `rounds` cases from a new seed; a difference names
/// the seed and the case, to run again.
fn differential(what: &str, rounds: usize, mut case: impl FnMut(&mut Random) -> Result<(), String>) {
    let seed = seed();
    let mut random = Random(seed);
    for n in 0..rounds {
        if let Err(difference) = case(&mut random) {
            panic!("{what}: ours and the audited libraries differ, case {n} of seed {seed} (CRYPTO_SEED={seed} to run it again): {difference}");
        }
    }
}
```

`impl FnMut(&mut Random) -> Result<(), String>` means "any closure that takes the generator and returns a result"; each test passes its own. `if let Err(difference) = ...` runs the block only when the result is an error, and binds the error's text to `difference`.

The AEAD test seals the same message with both, then opens it as sealed, or with one bit of the tag or the ciphertext flipped, and requires both to agree on the outcome and on the data left behind:

`crypto/tests/differential.rs:154-169`

```rust
#[test]
fn chacha20_poly1305() {
    differential("ChaCha20-Poly1305", rounds(), |r| {
        let (key, nonce) = (r.array::<32>(), r.array::<12>());
        let (aad, message) = (r.bytes_between(0, 80), r.some());
        let (mut a, mut b) = (message.clone(), message.clone());
        let (ta, tb) = (Ours::chacha20poly1305_seal(&key, &nonce, &aad, &mut a), Audited::chacha20poly1305_seal(&key, &nonce, &aad, &mut b));
        same("seal", (&a, ta), (&b, tb))?;
        let mut tag = ta;
        let changed = maybe_change(r, &mut tag, &mut a);
        let mut b = a.clone();
        let (ra, rb) = (Ours::chacha20poly1305_open(&key, &nonce, &aad, &mut a, &tag), Audited::chacha20poly1305_open(&key, &nonce, &aad, &mut b, &tag));
        same(&format!("open, {}", if changed { "changed" } else { "as sealed" }), (ra, &a), (rb, &b))
    });
}
```

Other tests cover X25519 with any 32 bytes as the point (off the curve, above p, top bit set), Ed25519 with the malleable twin S + L and random keys, HKDF near its output limit, and Argon2id with too little memory or too short a salt.

The first run found one difference: Ed25519 verification with random bytes as the public key. Ours says `BadKey`, the audited suite `Forged`. Both refuse, which is what matters, so verification compares accepted against refused, and the `Suite` documentation now says the reason may differ. A long run of 20,000 cases per algorithm found nothing else. The "negative zero" difference from the previous section needs one specific encoding that random inputs will not find; the vector tests keep it.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Seed | New every run, from the clock, printed on failure | A fixed seed: the same cases every time, nothing new ever tried |
| Size | 200 cases per algorithm by default (`CRYPTO_ROUNDS`) | Larger by default: it runs on every host test; 0.1 s in release, 0.9 s in debug |
| What is compared for signatures | Accepted or refused | The exact error: the libraries give different reasons for the same refusal |

### See it work

On the host:

```text
cd crypto && cargo test --release --features c,audited --test differential
```

Expected: 8 passed, a new seed each time. `CRYPTO_ROUNDS=20000` before it runs 100 times as many cases (about 10 s); `CRYPTO_SEED=` and a seed a failure named replays that failure. `make kernel64-test` runs it with every host test.

### Read more

- [195 Differential tests: ours against the audited libraries](../docs/journal/195-differential.md)

---

## Constant time and wiping

### The idea

**Timing side channel**: if code takes longer for some secret values than others, an attacker who can time it learns about the secret. The classic example is comparing a password byte by byte and stopping at the first difference: the time says how many bytes were right, and the attacker can guess one byte at a time. Other sources: a branch whose direction depends on a secret bit (the CPU's branch predictor makes one direction faster), and memory addresses that depend on a secret (the cache remembers them).

**Constant-time code** has no branch and no memory address that depends on a secret. Instead of "if bit, swap a and b", it computes a **mask** (all ones if the bit is 1, all zeros if 0) and does `t = mask & (a ^ b); a ^= t; b ^= t`, which swaps or not with the same instructions either way.

The trap: the source being constant-time is not enough. An optimising compiler may see that the mask is either 0 or all ones and turn the arithmetic back into a branch.

**Wiping**: a secret left in memory after use can be found later, in a crash dump, a swapped page, or by a bug that prints memory. Writing zeros over it seems enough, but a compiler may remove writes to memory that is never read again ("dead stores"). **Volatile** writes tell the compiler that the write itself matters and must not be removed.

### An analogy

A safe whose dial clicks louder on the right number can be opened by ear. Constant-time code is a dial that clicks the same on every number. Wiping is shredding the note with the combination, not just throwing it in the bin, where anyone can take it out. Where it stops: a perfect dial can still be read by other senses (power use, electromagnetic noise), which TheTaaJ does not try to address.

### How TheTaaJ does it

The constant-time primitives are in `ct.rs`:

`crypto/src/ct.rs:7-26`

```rust
pub fn equal(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let difference = a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y));
    // Through black_box, so the compiler cannot turn the fold back into
    // a loop that stops at the first difference.
    core::hint::black_box(difference) == 0
}

/// All ones if `bit` is 1, all zeros if 0 - a mask the optimizer
/// cannot see through. Hiding only `bit` is not enough: from `bit & 1`
/// LLVM still knows the mask is 0 or all ones, turns `mask & x` back into
/// a choice, and the x86 backend makes the choice a branch - on the
/// secret bit. K179 found exactly that in the X25519 ladder and Ed25519's
/// scalar multiplication (`test ..., 1; jne`), and dudect saw it in the
/// time. So the mask itself goes through black_box.
pub(crate) fn mask64(bit: u64) -> u64 {
    core::hint::black_box(0u64.wrapping_sub(bit & 1))
}
```

Rust notes: `a.iter().zip(b)` walks two slices side by side; `fold(0u8, |d, (x, y)| d | (x ^ y))` starts with 0 and ORs in the XOR of each pair, so the result is 0 only if every byte matched, and every byte is always looked at. `core::hint::black_box` is an identity function the optimiser must treat as opaque: it cannot know what comes out.

The masked swap used by X25519's ladder:

`crypto/src/field25519.rs:231-238`

```rust
    pub(crate) fn swap(bit: u64, a: &mut Fe, b: &mut Fe) {
        let mask = mask64(bit);
        for i in 0..5 {
            let t = mask & (a.0[i] ^ b.0[i]);
            a.0[i] ^= t;
            b.0[i] ^= t;
        }
    }
```

**The bug found (entry 196).** Before the fix, the mask was `0 - (black_box(bit) & 1)`: the *bit* went through `black_box`, but from `& 1` LLVM still knew the mask could only be 0 or all ones. It turned `mask & x` into a choice, and the backend made the choice a jump: `test byte ptr [rsp+528], 1; jne` in the X25519 ladder, on both CPUs. The timing test measured |t| = 34.6 for X25519 and 68.3 for Ed25519 signing, where anything above 10 is a leak. With `mask64` putting the mask itself through `black_box`, |t| fell to 1.3 and 1.4. Monocypher's own stayed near 1 throughout.

Three checks now guard this:

1. **The machine code** (`crypto/tools/branches.py`, `make crypto-ct-test`, part of `make test64`): compiles the crate for both CPUs and counts the conditional branches in 15 functions that handle secrets. A person read every one of them; each is on a loop counter, a length or a public value. The counts are in `crypto/tools/branches.txt`; for example `x86_64-unknown-none 1 x25519::x25519` (its loop's own back-edge). A count that grows fails the test until someone reads the new branch. With the old mask put back, it finds 4 to 7 new branches in each function.
2. **The time** (`crypto/examples/constant_time.rs`, `make crypto-timing`): dudect's method. Many calls, each with a fixed secret (zeros) or a random one, interleaved at random and timed with the cycle counter; then Welch's t-test between the two groups:

   `crypto/examples/constant_time.rs:63-78`

   ```rust
   /// Welch's t for two samples.
   fn welch(a: &[u64], b: &[u64]) -> f64 {
       let stats = |x: &[u64]| {
           let n = x.len() as f64;
           let mean = x.iter().map(|&v| v as f64).sum::<f64>() / n;
           let variance = x.iter().map(|&v| (v as f64 - mean).powi(2)).sum::<f64>() / (n - 1.0);
           (n, mean, variance)
       };
       let ((na, ma, va), (nb, mb, vb)) = (stats(a), stats(b));
       let spread = (va / na + vb / nb).sqrt();
       if spread == 0.0 {
           0.0
       } else {
           (ma - mb) / spread
       }
   }
   ```

   If the time does not depend on the secret, both groups have the same distribution and |t| stays small; a leak makes |t| grow with the number of samples. A deliberately leaky comparison is the **control**: it must show as a leak, and does, at |t| in the thousands. Statistical and slow (2 s per function), so not part of `make test64`.
3. **Wiping** (`crypto/tests/wiping.rs`, a host test): zero 64 KiB of stack, run one function under a 4 KiB pad, copy the stack out, and search it for values only the secret gives. An allocator checks that every block of 1 KiB or more freed during Argon2id comes back zeroed. A control function leaves its secret on purpose and must be seen.

The wiping test found four secrets left behind, all in ours (Monocypher and BearSSL left nothing): ChaCha20-Poly1305's one-time key block, AES-GCM's hash key H, and in debug builds Ed25519's expanded key and ChaCha20's working state. The fixes write into the caller's buffer instead of returning by value (a returned array is a copy on the stack), and wipe on drop. The wipes themselves:

`crypto/src/ct.rs:28-37`

```rust
/// Zeros over `secret`, in writes the compiler may not leave out as
/// unused (it could drop plain ones, the buffer being dead after).
#[allow(unsafe_code)]
pub fn wipe(secret: &mut [u8]) {
    for byte in secret.iter_mut() {
        // SAFETY: `byte` is a valid, aligned, exclusive reference.
        unsafe { core::ptr::write_volatile(byte, 0) };
    }
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}
```

The `compiler_fence` stops the compiler from moving other memory operations across the wipe.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where to look for branches | The compiled machine code, both CPUs | The source: K179 proved source-level constant time is not kept by LLVM |
| How a branch is judged | A person reads it once; the count is then fixed | A tool deciding: it "cannot tell a branch on a secret from one on a length" |
| Timing test in `make test64` | No: `make crypto-timing` by hand | Yes: statistical, and 2 s per function |
| Returning secrets | Into the caller's buffer (`block_into`, `finish_to`) | By value: a copy is left in the callee's frame |

What the checks cannot say, in the journal's words: "No leak seen is not none." The branch check sees branches, not variable-time instructions or cache behaviour (there are none of those by design: no tables indexed by secrets, no division of secrets). And "Rust copies values when it moves them, and no test can prove there is no copy anywhere."

### See it work

On the host:

```text
make crypto-ct-test
```

Expected: a table of 15 functions on both CPUs, each "as reviewed" (or "inlined"), and `crypto-ct-test passed`.

```text
make crypto-timing
```

Expected: the control row "leaks", every other row "no leak seen". Entry 196's table (with `CT_SECONDS=3`) shows, for example, X25519 ours |t| = 1.3, Ed25519 sign ours 1.4, the control 8110.9. It also shows the price of the computed S-box: our AES-GCM about 30 times slower than BearSSL's.

```text
cd crypto && cargo test --release --features c,audited --test wiping -- --nocapture
```

Expected: nothing left on the stack, no unwiped Argon2id memory.

### Read more

- [196 Constant time and wiping, checked: a branch on the secret bit, found and fixed](../docs/journal/196-constant-time.md)

---

## Encrypted swap

### The idea

**Swap** is disk space used as overflow memory: when RAM runs short, the kernel writes some pages to disk and reads them back when needed (chapter 04). Whatever was in those pages, a typed passphrase, a key, a document, goes to the disk and stays there after the machine is off. **Encrypted swap** encrypts each page before it is written, with a key that exists only in memory and only for this boot. When the machine is off, the key is gone and the swap file is noise.

Encryption alone is not enough against someone who can *change* the disk while the machine runs. They could swap two encrypted pages, or put back an old one. An AEAD with the page's **position** as associated data, and the tag kept somewhere the attacker cannot reach, stops that.

### An analogy

A lodger who keeps their belongings in a shared storeroom, each box locked with a padlock whose combination they keep in their head and forget when they move out. Each box is also labelled with its shelf, and the lodger notes the seal number of each box in a private notebook. A box moved to another shelf, or an old box put back, does not match the notebook. Where it stops: if the lodger's memory (RAM) is read while they are in, nothing helps.

### How TheTaaJ does it

`swapd` is the user-space service that keeps swapped pages in `/var/swap`. Since entry 313 it seals every page:

`user/src/bin/swapd.rs:66-101`

```rust
/// The key the pages are sealed with (K183): made at boot, never
/// stored, wiped when swapd ends.
struct Sealer {
    key: [u8; 32],
    /// Pages sealed: each one's nonce, never used twice with this key.
    sealed: u64,
}

impl Sealer {
    fn new() -> Option<Sealer> {
        let mut key = [0u8; 32];
        taaj::random(&mut key).ok()?;
        Some(Sealer { key, sealed: 0 })
    }

    /// Encrypts `page`, to be written at `at` in the file: the seal to
    /// open it with.
    fn seal(&mut self, at: u64, page: &mut [u8]) -> Seal {
        let nonce = self.sealed;
        self.sealed += 1;
        let tag = Audited::chacha20poly1305_seal(&self.key, &nonce_bytes(nonce), &at.to_le_bytes(), page);
        Seal { nonce, tag }
    }

    /// Decrypts `page`, read from `at`: false - and `page` not to be
    /// used - if it is not what was sealed there.
    fn open(&self, at: u64, page: &mut [u8], seal: &Seal) -> bool {
        Audited::chacha20poly1305_open(&self.key, &nonce_bytes(seal.nonce), &at.to_le_bytes(), page, &seal.tag).is_ok()
    }
}

impl Drop for Sealer {
    fn drop(&mut self) {
        crypto::ct::wipe(&mut self.key);
    }
}
```

Rust notes: `impl Drop for Sealer` gives the type a **destructor**: Rust calls `drop` automatically when a `Sealer` goes out of scope or its owner ends, so the key is wiped without anyone remembering to. `Option<Sealer>` is either `Some(sealer)` or `None`; `.ok()?` turns a failed `random` into `None` and returns it at once. Note `Audited::` : real secrets use the audited library.

The pieces:

- **Key**: 32 random bytes at each boot, only in swapd's memory. No key, no swap: swapd says so and stops (`[swapd] no random key to seal pages with: no swap`).
- **Nonce**: a count of pages sealed, so never repeated with this key.
- **Associated data**: the page's offset in the file. A page moved to another place fails.
- **Nonce and tag** (24 bytes per page) stay in swapd's memory, not in the file. A page put back with its old tag would otherwise open.
- **A page that fails** is given back as zeros, with a line saying so, as a disk's unreadable block would be.

### Why this way

From entry 313:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which library | The audited one (Monocypher) | Ours: the Era's rule is that real secrets wait for K180 |
| Cipher | ChaCha20-Poly1305 | AES-GCM: without the CPU's AES instructions it is slower, and constant time only by masking |
| Where nonces and tags are kept | swapd's memory | In the file beside the page: a page and its tag could be put back together |
| Associated data | The page's place in the file | None: a page could be moved to another place and still open |
| A page that fails its check | Zeros, and a line saying so | Stopping the program: a failed page is a lost page, like a disk's unreadable block |

### See it work

On the host: `make swap64-test` and `make aarch64-swap-test`. Each boots with 192 MiB of memory, writes and reads back 160 MiB of swap, then reads `/var/swap` from the disk image with `tfstool` and checks that none of `swapcheck`'s markers are there as written. The boot log must have:

```text
[swapd] ready: memory swapped to /var/swap, up to 1024 MiB, each page encrypted with a key made at boot
```

and the script ends with a line like `x86_64: /var/swap holds N pages, and none of swapcheck's markers as written` (entry 313 counted 40,939 pages on x86_64).

### Read more

- [313 Swap, encrypted](../docs/journal/313-crypto-2.md)

---

## The keyring: keys a program may use but never read

### The idea

A program that holds key bytes can lose them: to a bug that prints its memory, a crash report, a core file. The safer design keeps keys in one place, a **key service** (or a hardware security module, or a TPM), and lets programs *use* a key without ever *reading* it: "seal this", "sign that". Combined with capabilities, the right to use a key is a handle that can be passed, dropped, or revoked.

Keys that must survive a reboot are stored **wrapped** (encrypted) under a **master key**. The master key itself must come from somewhere: a passphrase, through a **key derivation function** (KDF) that is deliberately slow so that guessing passphrases is expensive; or a TPM, which can **seal** a key to the machine's measured state.

### An analogy

A bank's safe-deposit room: you never take the master key home. You ask the clerk to open your box, and you can give a friend a signed slip that lets them ask for the same thing. Where it stops: a clerk can be asked to do anything the slip allows, so a stolen slip is still a problem, only a smaller one than a stolen key.

### How TheTaaJ does it

`keyd` is the service; `keyring/` is all of its logic, tested on the host. A program is given a **channel to a key**, and on it asks keyd to seal and unseal, sign and give the public key, or derive another key. Dropping the channel lets go of the key, and keyd wipes it.

Each key has a kind, and does only what its kind does (`WRONG_KIND` otherwise): `seal`, `sign` (an Ed25519 seed), `sign-hybrid` (an Ed25519 seed and an ML-DSA-65 seed, 64 bytes, since keyring-pq-1), or `derive` (only for making other keys with HKDF). Either signing kind makes the signature blocks packages carry (`SignBlock`, by the rules of the package signing section): a `sign-hybrid` key signs only those, both halves over the same message, so a program that signs through the keyring gets the same scheme and the same check as a package. Its Ed25519 half is never used alone. Kept keys live in `/var/keys/NAME.key`, sealed under the master key and bound to their kind and name, so a renamed file does not open. The master key is kept nowhere: Argon2id makes it from the passphrase at each unlock (8 MiB, 3 passes, one lane, the parameters and a 16-byte salt kept in `/var/keys/ring`).

The keyring protocol's version 2 (`docs/protocols/keyring.md`) brought three requests at once: `SignBlock` (22, above), and two for encrypted TaajFS volumes (K184, tfs-crypt-4), both on `keyring.admin`. `Import` (23) keeps a 32-byte key made elsewhere - a volume's, made with `tfstool mkfs --encrypt` - as a kept key, sealed as a made one is, so that the file it came in can be removed (`keyring import seal NAME FILE`). `WaitUnlocked` (24) is answered once the ring is unlocked and, if a name is given, a key is kept by it: mnt asks it before it mounts a volume whose key is in the ring, so `/mnt` appears only when keyd can unwrap the volume's key.

The sealing construction derives a fresh key for every message:

`keyring/src/lib.rs:275-302`

```rust
/// The key one message is sealed with (see the crate's comment).
fn message_key<S: Suite>(key: &Secret, nonce: &[u8]) -> Secret {
    let mut once = Secret { bytes: [0; SECRET_MAX], length: 32 };
    // HKDF-Extract is HMAC with the salt as its key: the secret there,
    // the public nonce as the message - a PRF keyed by the secret.
    S::hkdf_sha256(key.bytes(), nonce, SEAL_INFO, &mut once.bytes[..32]).expect("32 bytes is in range");
    once
}

/// `data` sealed under `key`, bound to `aad`: `nonce || ciphertext || tag`.
pub fn seal<S: Suite>(key: &Secret, aad: &[u8], data: &[u8], random: &mut dyn Random) -> Result<Vec<u8>, Error> {
    if data.len() > DATA_MAX || aad.len() > AAD_MAX {
        return Err(Error::Length);
    }
    let mut nonce = [0u8; NONCE];
    random.fill(&mut nonce)?;
    Ok(seal_with::<S>(key, aad, data, &nonce))
}

fn seal_with<S: Suite>(key: &Secret, aad: &[u8], data: &[u8], nonce: &[u8; NONCE]) -> Vec<u8> {
    let once = message_key::<S>(key, nonce);
    let mut out = Vec::with_capacity(NONCE + data.len() + TAG);
    out.extend_from_slice(nonce);
    out.extend_from_slice(data);
    let tag = S::chacha20poly1305_seal(once.first(), &[0u8; 12], aad, &mut out[NONCE..]);
    out.extend_from_slice(&tag);
    out
}
```

Rust notes: `Secret` is a struct around a key's bytes (32, or a hybrid signing key's 64) with a `Drop` that wipes them, so every `once` key is wiped when the function ends. `&mut dyn Random` is a **trait object**: any type implementing `Random` (the kernel's generator in keyd, a seeded one in tests), chosen at run time. This is how the host tests can make the code deterministic.

```text
 seal(key, aad, data):
   nonce   = 24 random bytes
   once    = HKDF-SHA256(salt = key, ikm = nonce, info = SEAL_INFO)   (32 bytes)
   ct, tag = ChaCha20-Poly1305(once, nonce = 12 zero bytes, aad, data)
   result  = nonce || ct || tag
```

A wrong passphrase pauses unlocking for 1 s, doubled for each wrong one after (about a minute at most), while keyd keeps serving everything else. "keyring" makes keys for the moment; "keyring.admin" also unlocks, locks, lists, keeps and forgets. Locking forgets the master key and closes every channel to a kept key or one derived from it.

A second reader reviewed the crate and keyd and found real bugs, all fixed: keyd could block for ever when a Lock and a Make arrived in one wakeup (stale port readiness for a reused slot); any program given "keyring" could open any kept key by name (now only on keyring.admin); secrets moved when the key table grew and the old buffer was freed unwiped; Argon2's work area was cleared with a plain fill the compiler may drop; and a deleted ring file was taken for "no ring yet", which would have made every kept key unreadable for good.

### Why this way

From entry 327:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What a program holds | A channel to a key; keyd does the work | Key bytes handed to "trusted services": every such service is a place keys leak from |
| Sealing's nonce | 24 random bytes, a key per message by HKDF | A random 12-byte nonce: safe for 2^32 seals per key counted across boots, which keyd cannot count. A counter: lost the same way. XChaCha20: neither library offers it |
| The master key | Argon2id of a passphrase at each unlock | Kept in a file: then the file is the key. Sealed to a TPM: none on QEMU's machines yet (left for later) |
| Argon2id's cost | 8 MiB, 3 passes, kept in the ring's file | RFC 9106's 2 GiB: the test machines have 512 MiB |
| A wrong passphrase | Unlocking refused for a while, growing; keyd keeps serving | keyd sleeping it off: every program would wait, and init's watchdog would stop keyd |
| The passphrase's way in | Standard input from a file (`keyring unlock < FILE`); the keyboard only with `shown` | An argument: the shell logs every line it runs. The keyboard by default: what the terminal shows is in the system log (keyring-test found it there) |

Not done yet: unlocking at login and sealing the master key to a TPM (with users and passwords), changing the passphrase, and per-user or per-program rings.

### See it work

On the host: `make keyring64-test` (and `make aarch64-keyring-test`) boots twice on one disk. The first boot runs `keycheck`'s 44 checks; the second finds the ring, opens the kept key, refuses a typed unlock and takes one from a file. Then, from the host, it checks the passphrase is in neither `/var/keys` nor `/var/log/system.log`. Its last line:

```text
x86_64: keys used through keyd's channels and never read; the ring made, kept on the disk (94 + 81 bytes), found again and unlocked; the passphrase in neither /var/keys nor the system log; a package signed on the machine by a kept hybrid key (113 bytes), taken by pkg and by pkgtool
```

At TheTaaJ's shell (`make run64`), from entry 327's testing note:

| Type | You should see |
|---|---|
| `keyring state` | `keyring: locked` |
| `keyring unlock` | a refusal: ``keyring: give it from a file (keyring unlock < FILE), or say `keyring unlock shown` `` |
| `keyring make sign mine` then `keyring public mine` | `keyring: made mine, a sign key`, then 64 hex digits |
| `keyring make sign-hybrid pq` then `keyring sign pq TheTaaJ package 1 < FILE > signed` | `keyring: made pq, a sign-hybrid key`, then `keyring: N bytes signed by pq, a sign-hybrid key: a block of 3411 bytes`, N the file's size |

(The passphrase file is put on the disk from the host with `tfstool put build/run64.disk pass FILE`, so that it is never typed.)

### Read more

- [327 The keyring: keys a program may use but never read](../docs/journal/327-crypto-2b.md)

---

## Signed packages, and one format for every signature

### The idea

A **digital signature** on software proves two things: that it came from the holder of a particular private key, and that it has not been changed since. A system that **trusts** some public keys can then refuse software not signed by one of them.

Two subtle points:

- **Check before you parse.** A parser is the most likely place for a bug. If the signature is checked first, only data from a trusted signer ever reaches the parser, and an attacker who cannot sign cannot reach its bugs.
- **Domain separation.** If the same key signs packages and boot images, a signature on one must not be valid for the other, even if an attacker makes their bytes the same. Putting a **context** string ("this is a package, format 1") into what is signed prevents it.

### An analogy

A notary's stamp on a document, with the stamp also saying "deed of sale". The same stamp on the same paper cannot be passed off as a will. And a clerk checks the stamp before reading a word of the document. Where it stops: a notary's stamp can be copied by a forger with skill; an Ed25519 signature cannot be made without the private key.

### How TheTaaJ does it

`docs/signatures.md` defines one format, written by the first item that signed (packages, J98), for programs (K106) and the boot (K107) alike:

```text
  Signature block, appended to what it signs - read from its end:

  version 1, an Ed25519 key's (102 bytes):
  +------+---------+------------+--------------------------+--------------------+
  | TSIG | version | algorithm  | key id                   | signature          |
  |  4   |  1 = 1  | 1 = Ed25519|  32: SHA-256(public key) |  64: Ed25519's     |
  +------+---------+------------+--------------------------+--------------------+

  version 2, a hybrid key's (3411 bytes):
  +-------------------+------+---------+------------+--------------+-------------+
  | signature         | TSIG | version | algorithm  | key id       | signature   |
  | 3309: ML-DSA-65's |  4   |  1 = 2  | 2 = both   | 32: one id   | 64: Ed25519 |
  |                   |      |         |            | over both    |             |
  +-------------------+------+---------+------------+--------------+-------------+

  What is signed:  context (ASCII, at most 64)  0x00  SHA-256(bytes before the block)
                   [version 2: the 38 bytes TSIG..key id]
                   "TheTaaJ package 1"   a package
                   "TheTaaJ program 1"   reserved for signed programs
                   "TheTaaJ boot 1"      reserved for the boot
```

Since `pkgsig-pq-1` a key can be **hybrid**: an Ed25519 key and an ML-DSA-65 key (the post-quantum signature of the previous section) used as one, with one id over both. A hybrid signature is both signatures over the same message, and it checks only if both do. So it holds as long as either algorithm does: Ed25519 if ML-DSA turns out to have a flaw (it is young), and ML-DSA if a quantum computer breaks Ed25519. ML-DSA is also given the context as its own context string, which is domain separation again.

Checking, in order: a `TSIG` block must be there ("not signed"); version and algorithm a known pair; under a policy that takes only hybrid signatures, no version 1 ("hybrid signatures are required"); the key id a trusted key's of the block's kind ("signed by a key not trusted"); a version 1 block not by the Ed25519 half of a trusted hybrid key ("trusted only as hybrid"); every signature good ("forged"); only then is anything else read:

`pkg/src/signature.rs:300-333`

```rust
    if tail[4] == VERSION {
        if policy == Policy::RequireHybrid {
            return Err(Refused::ClassicOnly);
        }
        let key = trusted
            .iter()
            .find_map(|key| match key {
                PublicKey::Ed25519(public) if key.id::<S>() == id => Some(public),
                _ => None,
            })
            .ok_or(Refused::UntrustedKey)?;
        // The Ed25519 half of a hybrid key, trusted on its own too: the
        // hybrid key says both halves are needed.
        if trusted.iter().any(|other| matches!(other, PublicKey::Hybrid(hybrid) if hybrid.ed25519 == *key)) {
            return Err(Refused::Downgraded);
        }
        S::ed25519_verify(key, &message(context, digest, None), ed25519).map_err(|_| Refused::Forged)?;
        return Ok(PublicKey::Ed25519(*key));
    }
    let key = trusted
        .iter()
        .find_map(|key| match key {
            PublicKey::Hybrid(public) if key.id::<S>() == id => Some(public),
            _ => None,
        })
        .ok_or(Refused::UntrustedKey)?;
    let message = message(context, digest, Some(&tail[..38]));
    let mldsa: &[u8; mldsa::SIG] = block[..mldsa::SIG].try_into().map_err(|_| Refused::Unsigned)?;
    // Both: neither half is enough alone. Ed25519's first, as it costs
    // less; ML-DSA's is checked only if it passes - which refuses the
    // same blocks, and nothing here is secret to keep the time of.
    S::ed25519_verify(&key.ed25519, &message, ed25519).map_err(|_| Refused::Forged)?;
    S::mldsa65_verify(&key.mldsa, &message, context.as_bytes(), mldsa).map_err(|_| Refused::Forged)?;
    Ok(PublicKey::Hybrid(key.clone()))
```

Rust notes: `find_map` walks the trusted keys and returns the first one the closure maps to `Some`: here the first key of the block's kind whose id matches. `matches!` asks whether a value fits a pattern, here "a hybrid key whose Ed25519 half is this key". Each `?` returns the error at once, so Ed25519's signature is checked before ML-DSA's, which costs more, and ML-DSA's only if Ed25519's passed.

Two attacks are closed there. The **downgrade**: someone strips ML-DSA's half off a hybrid block and rewrites the rest as version 1. The Ed25519 half was made over a message holding the version 2 header, so it is no version 1 signature; and a version 1 block by a hybrid key's Ed25519 half is refused even where Ed25519 alone is allowed, since the key says both halves are needed. The **spliced key**: one key's Ed25519 half with another's ML-DSA half has an id of its own, so it is not trusted.

The **policy** says whether Ed25519 alone is still taken: the file `packages/policy` on the machine, `--policy` for pkgtool. By default it is, so every key and package made before stays good. `pkgtool key` now makes hybrid keys.

A package is then opened in exactly that order:

`pkg/src/lib.rs:435-441`

```rust
/// A package's bytes opened: its signature checked against `trusted`
/// under `policy` - before anything else in it is read - and then all of
/// it read.
pub fn open<'a, S: Suite>(bytes: &'a [u8], trusted: &[PublicKey], policy: Policy) -> Result<Package<'a>, Error> {
    let (signed, signer) = signature::verify::<S>(CONTEXT, bytes, trusted, policy).map_err(Error::Signature)?;
    parse::<S>(signed, signer)
}
```

A package holds a text header (`package`, `version`, `summary`, `needs`), the program's manifest, a table of files with modes and SHA-256 hashes, the bytes, and the signature. Reading is strict: it refuses absolute paths, `.` or `..`, names over 255 bytes (64 before entry 478, `names255-2`), control characters, duplicates, and anything at or under `var/packages` (where install records live; a second reader found a package could otherwise forge another package's record and take over its files). `tools/pkgtool` makes keys, packs, shows (only once the signature checks), and installs into a TaajFS image. Every test disk is now made of signed packages (78 of them), signed with the work tree's own key `build/signing.seed`, never committed.

The boot's signature (next-but-one section) did not use this block: it uses its own `TAAJSIG1` format with a detached `.sig` file. Signed programs (K106, where a program gets its manifest's grants only if signed) are not done yet; they wait for the shell to take grants from installed packages.

A package's signature says who made it, not whether it is the newest. A **repository** (J101) adds that. Its index lists each package's name, version, size, SHA-256 and needs, with a sequence number and an expiry, and is signed with the same block under the context `TheTaaJ repository 1`. `pkgtool repo DIRECTORY` makes one. On TheTaaJ, `pkg update https://HOST/PATH` (over TLS, the server's certificate under one in `/packages/anchors`) or `pkg update /mnt/...` (a USB stick) takes an index only if:
- its signature checks;
- its sequence is not lower than the last one seen from that repository, and if it is the same, it is the same index (`/packages/seen/NAME`);
- it has not expired.

Then each package fetched must have the index's size and hash before `pkg add`'s own checks. An old index replayed, a mirror that stops updating (past the expiry), and a package swapped for another validly signed one are all refused. A stolen repository key, and a mirror that only slows down, are not handled (TUF's threats, listed in `pkg/src/repo.rs`). `make repo64-test` shows it on both CPUs.

An update (J102) switches the whole set in one RENAME of `/packages/active`. It keeps the set it replaced, as `active.previous` with every package that set names, until `pkg confirm` says the new set has run. Until then, `pkg rollback` puts the old set back, also in one step, so a crash leaves one set or the other in use (`pkg/src/switch.rs`; `make update64-test` reboots between the steps).

### Why this way

From entry 324:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What is signed | A context and the SHA-256 of the bytes | The bytes themselves: Ed25519 reads its message twice, so a big package would be held whole twice; and a context keeps a package signature from being a boot signature |
| Signature before reading | Checked first; only signed bytes read | Reading, then checking: every parser bug reachable by anyone who can hand over a file |
| Header | Lines of text | Binary fields: people read headers too (`pkgtool show`) |
| Overwriting | Refused unless the file is the same package's | Last one wins: a package could quietly replace another's program |
| The build's key | One per work tree, under `build/` | One in the repository: "a private key anyone can read signs nothing worth trusting" |

### See it work

On the host, after `make user64`:

```text
tools/pkgtool/target/release/pkgtool installed build/serial64.log.disk
```

lists each program at `0.1.0`. A package checked against a key that did not sign it says `signed by a key not trusted`. Host tests: `cargo test --features audited` in `pkg/` (11 tests, each suite reading what the other made) and `cargo test` in `tools/pkgtool`.

### Read more

- [324 Packages: a signed format, and the test disks made of them](../docs/journal/324-crypto-1.md)
- [docs/signatures.md](../docs/signatures.md)

---

## The audit log

### The idea

An **audit log** records security-relevant actions: who was given which power, which service was stopped, when the machine was switched off. It is for after the fact: to find out what happened. For it to mean anything, it must be **append-only** in practice and writable only by the parts of the system that actually hold power; a log anyone can write proves nothing.

### An analogy

A building's key register at the front desk, where only the desk clerk writes, and only the manager can read. Where it stops: a real register is on paper; this one keeps only its newest 512 records in memory (all of them on disk).

### How TheTaaJ does it

`auditd` keeps the log. Only init and the registry hold its writing channel, "audit.in". Init writes when a service is stopped or started when asked, when it starts again, when the machine is switched off or reset, and when its watchdog stops or gives up on a service. The registry writes every set of names it gives a program. Reading takes "audit", which only the `audit` program is given (its manifest is one line: `uses audit`).

Init never waits for the log:

`user/src/bin/init.rs:3496-3505`

```rust
/// Says what init did with its power to the audit log (K113). Never
/// waits: a full log is a lost record, not a stuck init.
fn audit(text: &str) {
    let channel = AUDIT.load(core::sync::atomic::Ordering::Relaxed);
    if channel != 0 {
        let mut record = alloc::vec![abi::audit::RECORD];
        record.extend_from_slice(text.as_bytes());
        let _ = taaj::send(channel, &record, &[]);
    }
}
```

`let _ = ...` deliberately ignores the result: a failed send is a lost record, by design.

auditd numbers each record and cleans it before keeping it, so a writer cannot inject fake lines with newlines or control characters:

`servicefile/src/audit.rs:9-41`

```rust
/// A record's text, made safe to keep: one line, no control
/// characters, at most LINE_MAX bytes (cut at a character).
pub fn clean(text: &str) -> String {
    let mut line: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    while line.len() > LINE_MAX {
        line.pop();
    }
    line
}

pub struct Log {
    /// (number, ticks, text), oldest first.
    records: VecDeque<(u64, u64, String)>,
    next: u64,
    most: usize,
}

impl Log {
    /// A log keeping the newest `most` records.
    pub fn new(most: usize) -> Log {
        Log { records: VecDeque::new(), next: 0, most: most.max(1) }
    }

    /// Adds a record at `ticks`: its number.
    pub fn add(&mut self, ticks: u64, text: &str) -> u64 {
        if self.records.len() == self.most {
            self.records.pop_front();
        }
        let number = self.next;
        self.records.push_back((number, ticks, clean(text)));
        self.next += 1;
        number
    }
```

`VecDeque` is a double-ended queue: cheap to push at the back and pop from the front, which is what a "keep the newest N" log needs. `line.pop()` removes the last character (not byte), so a cut never splits a UTF-8 character.

Each record is also appended to `/var/log/audit`.

### Why this way

From entry 301:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What is audited | What init and the registry do with power | Every spawn: "the shell's every `ls` would bury the rest" |
| Who writes | Only init and the registry hold the writing channel | Any service: "a log anyone can write proves nothing" |
| A full log | The record lost | Waiting: "the supervisor must never hang on a log" |

Not audited yet: spawns, kills by programs, the kernel's own decisions.

### See it work

On TheTaaJ (typed by `make boot64-test`): `setting set time.zone utc`, then `audit`. The Makefile's `EXPECT_SETTINGS` checks lines such as:

```text
N TICKS init: stopped dev, when asked
N TICKS registry: shell gave setting: settings=settings.change settings.admin
```

(each starting with the record's number and its time in ticks). The host test is `cargo test` in `servicefile/`.

### Read more

- [301 The machine's settings, and an audit log](../docs/journal/301-services-6.md)

---

## The kernel's log behind a right

### The idea

Many kernels let any process write to the kernel's own log or console. That is a small but real hole: a program can fill the log (hiding what matters), or write lines that look like the kernel's own (fooling whoever reads it). Making it a **right** that is passed on deliberately closes it.

### An analogy

The public address system in a station. Staff can announce; a passenger cannot walk up to the microphone. Where it stops: here the right is passed down at start, so a member of staff can let a helper speak too.

### How TheTaaJ does it

The system call `DEBUG_WRITE` is refused unless the process was given the right when it started:

`kernel/kernel64/src/syscall.rs:204-213`

```rust
fn debug_write(pointer: u64, length: u64) -> Result<u64, Error> {
    // Behind a right (K111): whoever was not given it cannot fill the
    // console or the system log. (0 bytes: the way to ask whether one
    // may.)
    if !process::current().is_some_and(|process| process.may_log()) {
        return Err(Error::AccessDenied);
    }
    if length > abi::DEBUG_WRITE_MAX {
        return Err(Error::InvalidArgument);
    }
```

Who gets it is decided at process start:

`kernel/kernel64/src/process.rs:1521-1529`

```rust
pub fn start(loaded: &Loaded, handles: Vec<(Object, Rights)>, argument: u64) -> ThreadId {
    let process = &loaded.process;
    // The kernel's log (K111): a process the kernel starts may write it;
    // one a process starts, if that one may and passed it on.
    let may_log = match current() {
        None => true,
        Some(starter) => starter.may_log() && argument & abi::startup::LOG != 0,
    };
    process.may_log.store(may_log, Ordering::Relaxed);
```

`match current() { None => ..., Some(starter) => ... }` handles both cases of an `Option`: no current process means the kernel itself is starting this one.

The chain: the kernel's own processes have it; keeper passes it to init, init to every service; the shell asks init to pass it to the programs it runs; libc's `posix_spawn` passes it on only if the asking program has it.

### Why this way

From entry 302:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Its form | A right given at start | A handle: a ninth startup handle the display has no room for |
| Who keeps it | Every service, and every program the shell runs | Only the services: the window programs say what they do in the log, and the tests read it |

### See it work

On TheTaaJ (typed by `make boot64-test`):

```text
with programs logcheck
```

Expected (from `EXPECT_LOGRIGHT`):

```text
logcheck: may write the kernel log: yes
logcheck: the child may write the kernel log: no; its write refused: yes
```

### Read more

- [302 The kernel's log behind a right, and one copy per message](../docs/journal/302-ipc-4.md)

---

## Bus mastering and the IOMMU

### The idea

A device that can **bus master** reads and writes memory by itself (**DMA**, direct memory access), without the CPU. That is how a network card puts received packets into memory. But the CPU's page tables do not apply to devices: a device told to write to address X writes to physical address X, whatever is there. In a microkernel, the driver is an ordinary program, confined by the kernel, yet it can tell its device to write anywhere. A buggy or hostile driver can therefore overwrite the kernel through its device.

Two defences:

- Switch bus mastering **off** when no driver is using the device.
- An **IOMMU** (Intel VT-d, AMD-Vi, Arm SMMU): page tables for devices. Each device's DMA addresses are translated through tables the kernel controls; anything not mapped is refused and recorded as a fault.

### An analogy

A delivery van (the device) that can drive into the warehouse and drop goods anywhere. Bus mastering off is locking the gate when no one is expecting a delivery. An IOMMU is a gate guard with a list: this van may only unload at bays 3 and 4. Where it stops: the guard only knows the list the kernel gives; a wrong list is still wrong.

### How TheTaaJ does it

Chapter 09 explains the hardware. In short:

- **Bus mastering follows the driver** (entry 172). It is on exactly while a `BusMaster` object is alive, one shared by every handle a driver holds. When the last handle closes, however the driver ended, Rust's `Drop` switches DMA off:

`kernel/kernel64/src/device.rs:103-124`

```rust
/// While one of these is alive - a driver's handle to it, or a copy -
/// the device may do DMA (K77, TheTaaJ entry 172). Every handle shares
/// one; the last closed, as when its driver ends whatever the way, the
/// kernel switches bus mastering off, and the device can write memory
/// no more until a new driver asks again. Until K77 it stayed on from
/// the first BAR until the machine was switched off.
pub struct BusMaster {
    device: Arc<Device>,
}

impl Drop for BusMaster {
    fn drop(&mut self) {
        // Under the device's lock, which `bus_master` holds while it
        // makes a new one and switches DMA on: a new driver's, made just
        // as the old one's last handle closed, is then either seen here
        // (alive: DMA stays on) or made after (and switches it on again).
        let held = self.device.master.lock();
        if held.strong_count() == 0 {
            switch_bus_master(&self.device, false);
        }
    }
}
```

Rust notes: `Arc<Device>` is a reference-counted shared pointer (several owners; freed when the last goes). The device keeps only a `Weak` pointer to the `BusMaster`: it can find it while alive, but does not keep it alive. `strong_count() == 0` asks "is anyone still holding it?".

- **The IOMMU** (entry 317, Intel VT-d on the PC): at boot the kernel reads the ACPI DMAR table; on a machine with one remapping unit for every function (QEMU's and many PCs), every PCI function gets its own **domain**, with empty page tables, as it is handed to init. A device's DMA memory is mapped for it one to one, so drivers did not change. Then translation goes on: `[iommu] translation on: each device reaches only the memory given to it`. A refused DMA is logged, for example `[iommu] refused: 00:04.0 writing 0x1000000 - not writable (reason 0x05)`. A new call, `DMA_MAP`, lets a driver map one of its own memory objects for its device and take it back.

VT-d's interrupt remapping (branch `vtd-ir-2`): each unit remaps the messages of the devices it translates and of the I/O APICs it names - a device raises only its own interrupts. Not done: AMD-Vi's interrupt remapping. (On AArch64 the SMMU confines DMA; with GICv2m, not an ITS, a device's MSIs are not isolated: it can raise any of the frame's interrupts.)

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| When bus mastering is on | While a driver holds the device | From the first BAR until power-off, as before entry 172 |
| Device addresses under the IOMMU | The same as physical, mapped one to one for the DMA memory | New addresses: every driver would have changed (entry 317 says "no driver changed") |

### See it work

On the host: `make iommu64-test` boots a q35 machine with QEMU's VT-d, an NVMe disk and QEMU's `edu` teaching device. Its last line:

```text
the IOMMU confined each device: NVMe's disk worked through it, edu reached its own memory and a page mapped for it, and its write after the mapping closed was refused
```

### Read more

- [172 Bus mastering tied to a handle](../docs/journal/172-bus-master.md)
- [317 The serial port's own interrupt, a queue per CPU, and an IOMMU](../docs/journal/317-devices-irq-dma.md)
- Chapter [09-drivers-and-devices.md](09-drivers-and-devices.md)

---

## TLS 1.3

### The idea

**TLS** (Transport Layer Security) protects a TCP connection: it makes it confidential (no one can read it), authentic (you are talking to who you think) and intact (no one can change it unseen). TLS 1.3 does it in three steps: a **handshake** where both sides agree a shared secret by key agreement (X25519 here); the server proving its identity with a **certificate** chain signed up to a trusted **anchor** (root); and a **key schedule** that derives every traffic key from the shared secret with HKDF. Records are then sealed with an AEAD.

### An analogy

Two strangers agree a secret code in a crowded room by a mathematical trick (key agreement); one shows an ID card stamped by an office both trust (certificate); from then on they speak in code. Where it stops: the ID card only proves the office vouched for the name; it cannot prove the person is honest.

### How TheTaaJ does it

The `tls/` crate is taught in detail in chapter 14. For security, the points are:

- It is "bytes in, bytes out": no channels, no clock, no randomness of its own. So the whole protocol runs on the host and is tested byte for byte against RFC 8448's recorded handshake, and against OpenSSL 3.5 in both directions.
- It is generic over `Suite`, and `tlsget` uses `Connection<crypto::Audited>`, as the Era's rule says.
- Every secret is wiped when no longer needed. The handshake secret, from the key exchange's shared secret (X25519's, P-256's, or since mlkem-1 the hybrid X25519MLKEM768's):

`tls/src/keys.rs:103-113`

```rust
/// The handshake secret, from the X25519 shared secret.
/// `shared`: the key exchange's secret - 32 bytes for X25519 and
/// P-256, 64 for X25519MLKEM768 (ML-KEM's and X25519's, mlkem-1).
pub fn handshake_secret<S: Suite>(shared: &[u8]) -> [u8; HASH] {
    let mut early = extract::<S>(&[0; HASH], &[0; HASH]);
    let mut derived = derive_secret::<S>(&early, b"derived", &S::sha256(&[]));
    let secret = extract::<S>(&derived, shared);
    wipe(&mut early);
    wipe(&mut derived);
    secret
}
```

- Certificates: only Ed25519 keys, DER read strictly, names checked as RFC 6125 says. A review by a second reader found that a pinned leaf certificate could sign certificates for any name (shown with OpenSSL); an anchor now signs only if it is a CA allowed to sign certificates.
- Not done: RSA and ECDSA certificates (most of the Web's), resumption, a system trust store.

### Why this way

From entry 323:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The crate's shape | Bytes in and out, no I/O | Over `taaj::net` directly: neither the host tests nor RFC 8448's trace could drive it |
| Certificates | Ed25519 only, checked strictly | RSA and ECDSA now: big-number and P-256 arithmetic, in neither suite |
| HelloRetryRequest | Refused | Answered: the client offers X25519 with its share, so only a cookie could be asked for, and no tested server asks |

### See it work

On the host: `cd tls && cargo test --features audited` (29 tests). On TheTaaJ, with `openssl s_server` running on the host (exact command in entry 323), `tlsget 10.0.2.2 4433 taaj.test root.der` prints `tlsget: TLS 1.3 with taaj.test, ...; its certificate checked` and then `HTTP/1.0 200 ok`. `make tcp64-test` runs it.

### Read more

- [323 Sockets that outlive the network service, and TLS 1.3](../docs/journal/323-net-8.md)
- Chapter [14-networking.md](14-networking.md)

---

## Secure Boot and measured boot

### The idea

Everything above assumes the kernel is the real one. **Verified boot** builds a **chain of trust**: each stage checks the next stage's signature before running it. On PCs and Arm servers, **UEFI Secure Boot** is the first link: the firmware runs only a loader signed by a key in its database. But it checks only the loader. If the loader then runs any kernel it finds, the chain ends there.

**Measured boot** is different. It does not stop anything; it **records** what ran. A **TPM** (Trusted Platform Module, a small security chip) has **PCRs** (platform configuration registers) that can only be **extended**: new value = SHA-256(old value || hash of what was loaded). There is no way to set a PCR to a chosen value, so its final value proves the exact sequence of what was measured. Later, the TPM can **attest** this to a remote party, or release a sealed key only if the PCRs match.

### An analogy

Secure Boot is a guard at each door who checks the next guard's badge. Measured boot is a tamper-proof logbook at each door: it does not stop anyone, but afterwards it shows exactly who went through, in what order, and the ink cannot be erased. Where it stops: a logbook nobody reads protects nothing; TheTaaJ's kernel does not yet read its PCRs.

### How TheTaaJ does it

Since entry 349 (item K107), TheTaaJBoot's UEFI loader closes the chain. Each kernel has a detached signature beside it, `kernel.elf.sig` (AArch64: `Image.sig`): the magic `TAAJSIG1` and a 64-byte Ed25519 signature. The public key is compiled into the loader (`kernel-key.h`), and Monocypher, compiled into the loader freestanding, checks it.

`bootloader/src/boot/uefi/verify.h:117-138` (TheBootloader at the commit main records, 1cbc06d)

```c
/* Says what the kernel's signature is, and whether it may be booted:
 * with Secure Boot on (`Secure`), only with a good one. */
static int KernelAllowed(const CHAR16 *Path, const void *File, UINTN Size, int Secure)
{
    int Found = KernelSignature(Path, File, Size);
    if (Found == SIGNATURE_GOOD) {
        /* The key's first 8 bytes name it: which key the build has. */
        Print(L"  kernel signature: good (Ed25519, key ");
        PrintHexBytes(TaajKernelKey, 8);
        Print(L")\r\n");
        return 1;
    }
    if (Found == SIGNATURE_NONE) {
        Print(L"  kernel signature: none (");
        Print(Path);
        Print(L".sig)");
    } else {
        Print(L"  kernel signature: does not match");
    }
    Print(Secure ? L": not booting it under Secure Boot\r\n" : L": booting it, as Secure Boot is off\r\n");
    return !Secure;
}
```

The rule: with Secure Boot on (the firmware's `SecureBoot` variable), only a good signature boots. With it off, the kernel boots anyway and the loader says what it found. With A/B kernels (chapter 02), a new kernel being tried whose signature is not good gives way to the known-good one.

The signing tool, `tools/kernel-sign.c`, checks each signature it makes before writing it:

`tools/kernel-sign.c:125-143`

```c
static int sign(const char *key, const char *file)
{
    unsigned char secret[64], signature[MAGIC_SIZE + 64];
    if (read_secret(key, secret) != 0) return 1;
    size_t size;
    unsigned char *bytes = slurp(file, &size);
    if (!bytes) return fail("cannot read", file);
    memcpy(signature, MAGIC, MAGIC_SIZE);
    crypto_ed25519_sign(signature + MAGIC_SIZE, secret, bytes, size);
    /* Checked at once with the public half: a signature that would not
     * pass is never written. Then the secret is wiped. */
    int good = crypto_ed25519_check(signature + MAGIC_SIZE, secret + 32, bytes, size) == 0;
    crypto_wipe(secret, sizeof secret);
    free(bytes);
    if (!good) return fail("the signature made does not check", file);
    char sig[4096];
    if (snprintf(sig, sizeof sig, "%s.sig", file) >= (int)sizeof sig) return fail("name too long", file);
    return spill(sig, signature, sizeof signature, 0) == 0 ? 0 : fail("cannot write", sig);
}
```

Its first version had the two middle lines the other way round: it wiped the secret, then checked with the wiped key's "public half", so every check failed. That is bug 1 of entry 349.

The key pair is made once in `build/keys/`, never committed; `KERNEL_KEY=` names another for a real installation.

**Measured boot**: the loader hashes the kernel into **PCR 9** through the firmware's TCG2 protocol (`HashLogExtendEvent`, event type EV_IPL, "TheTaaJ kernel"), which also puts it in the TPM's event log, then reads PCR 9 back and prints it. With no TPM, it says so and boots unmeasured. A failure to measure is said, never fatal: "the measurement is for whoever later asks the TPM, not a check made here".

```text
  firmware (Secure Boot)  --checks-->  TheTaaJBoot (signed with sbsign)
  TheTaaJBoot             --checks-->  kernel.elf  (Ed25519, kernel.elf.sig)
  TheTaaJBoot             --extends--> TPM PCR 9 = SHA-256(PCR 9 || SHA-256(kernel))
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Under Secure Boot, a bad or missing signature | Not booted | Booted with a warning: the chain of trust would end at the loader |
| With Secure Boot off | Boot, and say what was found | Refuse: an unsigned developer build could not boot anywhere |
| The loader's Makefile | No default for `MONOCYPHER` or `KEY_HEADER_DIR` | A default: "a loader that could not check a kernel would boot any kernel under Secure Boot" |
| A failed measurement | Said, never fatal | Fatal: the measurement is evidence for later, not a gate (my reading of entry 349's wording) |
| Signing format | `TAAJSIG1` detached signature of the kernel's bytes | `docs/signatures.md`'s `TSIG` block with "TheTaaJ boot 1": that context stays reserved; entry 349 chose a separate magic "so a later format can be told apart". The journal does not say why the shared block was not used. |

Not done: the kernel does not read the event log or PCRs itself (attestation would build on that), and the loader's own signing for a real machine needs the user's own db key; the tests use Debian's public test key, "worthless for anything else".

### See it work

On the host (about 32 s and 31 s):

```text
make secureboot64-test
make aarch64-secureboot-test
```

Each boots four times with OVMF's (or AAVMF's) Secure Boot firmware, Debian's test key enrolled and a TPM from `swtpm`: the signed loader with a signed kernel (`Secure Boot: on`, `kernel signature: good (Ed25519, key ...)`, `measured the kernel into the TPM: PCR 9 is ...`, which the test compares with SHA-256(32 zero bytes, SHA-256(the kernel)) computed on the host); the unsigned loader (refused by the firmware: `Access Denied`); a kernel with one byte changed (`kernel signature: does not match: not booting it under Secure Boot`); and Secure Boot off. The last line:

```text
Secure Boot (x86_64): the signed loader ran and the unsigned one did not; the loader booted the kernel whose Ed25519 signature is good, refused a changed one, and booted an unsigned one only with Secure Boot off; measured boot: PCR 9 = SHA-256(zeros, SHA-256(the kernel)), as the host computes
```

### Read more

- [349 Secure Boot's second half and measured boot](../docs/journal/349-boot-4.md)
- Chapter [02-booting.md](02-booting.md)

---

## Summary

- TheTaaJ's security goal is capabilities and least authority: a program reaches only what it was handed. There is no separate threat-model document; the attackers defended against can be read from the journal entries.
- The CPU's guards are on wherever the CPU has them: SMEP and SMAP on the PC, PAN on AArch64, with no exceptions needed because the kernel copies through frames, not user addresses.
- Speculation: enhanced IBRS, IBPB between programs and `verw` where the CPU needs them; separate page tables for programs on Intel CPUs that leak (Meltdown), costing about 0.9 µs per IPC round trip.
- ASLR randomizes the stack (16,384 places), the memory search base (about 6 billion), Rust programs' code (2^28 places, as static PIEs relocated by the kernel), and with `place=random` the kernel itself (about 500 places).
- C programs get a random stack guard and stack probes; libc++ and the LLVM port do not yet.
- Every `unsafe` must say why (`make unsafe-check`); Miri checks the host tests; the kernel survives a quarter of a million random system calls in each `make test64`, and the parsers are fuzzed on the host.
- Least authority is measured, not only claimed: `escape` hands programs a few handles with few rights and tries every way past them each run; Linux's serious bug kinds are checked one by one against the design, and those still possible here (integer overflow in release builds, Spectre v1 gadgets, logic races in `unsafe` memory code) are said.
- The kernel's random numbers come from a ChaCha20 generator with fast key erasure, seeded at boot from the CPU's instruction where present, timings and the date, and never block.
- TheTaaJ wrote its own crypto library, checked against 3,300 vectors, against Monocypher and BearSSL on random inputs every run, for branches in the machine code, for timing with dudect's method, and for leftover secrets. That work found and fixed a real branch on the secret bit introduced by the compiler.
- Real secrets use the audited libraries: encrypted swap, the keyring, package signing, `tlsget`.
- The keyring gives programs channels to keys, never the keys; kept keys are sealed under a master key made by Argon2id from a passphrase.
- Packages and kernels are signed with Ed25519; packages are checked before a byte is parsed; under Secure Boot the loader boots only a kernel with a good signature and measures it into PCR 9.
- The audit log and the kernel's log are each writable only by those given the right; bus mastering follows the driver, and the IOMMU confines each device to its own memory.

## Glossary

- **AC flag**: an x86 flag that, when set, turns SMAP off for the kernel; cleared by `clac`.
- **AEAD**: authenticated encryption with associated data; encrypts and tags in one step.
- **Anchor**: a certificate trusted without a further signature (a root, or a pinned certificate).
- **Argon2id**: a slow, memory-hungry password hash (RFC 9106).
- **ASLR**: address space layout randomization; putting code, stack and memory at random addresses.
- **Associated data**: data an AEAD's tag covers but does not encrypt (swap uses the page's place).
- **Audit log**: a record of what was done with power, writable only by those who hold it.
- **Bus mastering**: a device reading and writing memory by itself (DMA).
- **Capability**: an unforgeable token naming an object with rights to use it.
- **Chain of trust**: each boot stage checking the next before running it.
- **Constant time**: code whose time and memory accesses do not depend on secrets.
- **Context (signing)**: a string naming the kind of thing signed, so one signature cannot serve another kind.
- **Control (test)**: a case built to fail, proving the test can see what it looks for.
- **CSPRNG**: a cryptographically secure pseudo-random number generator.
- **Differential test**: the same inputs to two implementations; any difference fails.
- **Direct map**: the kernel's mapping of all physical memory, used for its copies.
- **DMA**: direct memory access by a device.
- **dudect**: a method for detecting timing leaks with Welch's t-test on fixed-versus-random inputs.
- **Entropy**: unpredictability, measured in bits.
- **Fast key erasure**: replacing a generator's key on every request so past output cannot be recovered.
- **Fuzzing**: testing with large numbers of generated inputs.
- **Guard (stack protector)**: a random value between locals and the return address, checked before return.
- **HKDF**: a key derivation function built on HMAC (RFC 5869).
- **IBPB**: indirect branch prediction barrier; drops trained branch predictions.
- **IBRS / enhanced IBRS**: keeps less privileged code's branch training out of the kernel.
- **IOMMU**: page tables for devices; VT-d on Intel.
- **Key id**: the SHA-256 of a public key, naming it in a signature block.
- **Malleable signature**: a second valid signature derived from a first without the key.
- **Manifest**: a program's list of service names it may ask for.
- **Mask**: all ones or all zeros, used to choose without a branch.
- **MDS**: microarchitectural data sampling; leaking data from CPU buffers. Cleared with `verw`.
- **Measured boot**: hashing each loaded stage into a TPM's PCRs.
- **Meltdown**: reading kernel memory through speculation on CPUs that check permissions late.
- **Nonce**: a number used once with a key.
- **PAN**: Privileged Access Never; AArch64's equal of SMAP.
- **PCR**: a TPM register that can only be extended, never set.
- **PIE / static PIE**: a position-independent executable; static means without shared libraries.
- **Relocation**: a note telling the loader to write the image's base plus a number at an address.
- **Retpoline**: a compiler rewrite of indirect branches against Spectre v2; not available to TheTaaJ's Rust.
- **Secure Boot**: UEFI firmware running only signed loaders.
- **Separate tables**: page tables for a program that map almost none of the kernel (kernel page-table isolation).
- **Side channel**: information leaking through time, caches or other effects instead of outputs.
- **SMAP / SMEP**: x86 bits that stop the kernel touching or running user pages.
- **Spectre v2**: branch target injection through trained indirect-branch predictions.
- **Stack clash**: a big frame stepping past the guard page; stopped by stack probes.
- **Suite**: TheTaaJ's crypto trait, implemented by `Ours` and `Audited`.
- **TPM**: trusted platform module, a security chip with PCRs and sealed keys.
- **Trait**: a Rust list of functions a type promises to have.
- **Volatile write**: a write the compiler must not remove, used for wiping.
- **Wycheproof**: Google's collection of edge-case test vectors for crypto libraries.
