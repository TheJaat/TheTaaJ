# 06. Processes and system calls

This chapter is about programs: how TheTaaJ runs code it does not trust, how that code asks the kernel for things, and how one program starts, watches and stops another. It starts with the CPU's privilege levels and the door between user mode and the kernel (the system call). Then it follows a program's life: its file is checked and loaded, it is given its handles and arguments, it runs threads, it may be killed, and it ends. After that come the parts built on top: starting programs from C through init, handing open files to a child, the first process that keeps init alive, and the tools that show what is running.

Read [Overview](01-overview.md) first. Rings, the GDT and the TSS are explained in [The x86_64 CPU](03-x86_64-cpu.md); this chapter assumes them. Page tables and address spaces are in [Memory](04-memory.md). Threads and the scheduler, which every process runs on, are in [Threads and scheduling](05-threads-and-scheduling.md). Handles, rights and channels, which a process holds and passes on, are in [IPC and capabilities](07-ipc-and-capabilities.md). Files and `/proc` are in [Storage and file systems](10-storage-and-file-systems.md). The shell is in [Shell, terminal and tools](11-shell-terminal-and-tools.md), and the C library in [The C library](12-the-c-library.md). The AArch64 side of the system call is in [AArch64 and portability](17-aarch64-and-portability.md).

Kernel paths below are in the TheKernel submodule, under `kernel/kernel64/src/`, unless they start with `kernel/abi/`, `user/` or `libc/`.

---

## 1. Rings, address spaces and the way into ring 3

### The idea

An operating system runs code it did not write and cannot trust: a program may have bugs, or may be hostile. The CPU helps by running code at two privilege levels. On x86_64 these are **rings**: ring 0 for the kernel, ring 3 for programs (chapter 03). In ring 3, some instructions are refused (turning interrupts off, changing page tables, talking to devices), and memory marked "supervisor only" cannot be touched.

A **process** is the unit the kernel protects. In TheTaaJ it is three things:

1. **An address space**: its own page tables. The lower half of the virtual addresses holds the program. The upper half is the kernel, the same in every process, but mapped without the USER bit, so ring 3 cannot read a byte of it.
2. **One or more threads** running in that address space (chapter 05).
3. **A handle table**: the list of kernel objects the process may reach (chapter 07). There is no other way to reach anything.

There is no instruction "enter user mode". The trick is to **return** into it. When an interrupt arrives, the CPU pushes the old instruction pointer, code segment, flags, stack pointer and stack segment. `iretq` pops them back. If the code segment popped says ring 3, the CPU is in ring 3 afterwards. So the kernel builds, by hand, the frame an interrupt would have pushed, and executes the return.

### An analogy

A bank. Customers (programs) stay in the hall; the vault (the kernel) is behind a counter. The vault is in the same building, and customers can see the door, but it does not open for them. Each customer has their own safe-deposit box (address space). To enter the hall for the first time, a customer is shown out through the staff door, as if they had always been outside.

Where the analogy stops: a bank customer can wander around the hall freely. A program in TheTaaJ cannot even see other customers' boxes. They are not "locked"; they are simply not in its address space.

### How TheTaaJ does it

The process module's header says what a process is:

`kernel/kernel64/src/process.rs:1-16`
```rust
//! Processes: an address space, and the threads running in it - one at
//! first, more if the program asks (THREAD_CREATE).
//!
//! The lower half of the address space is the process's own; the upper
//! half is the kernel, shared by every process but inaccessible from
//! ring 3 (no USER bit). A process's frames are marked OWNED, so tearing
//! down its page tables returns every one of them.
//!
//! A process also has a handle table (cap.rs): the only way it can reach
//! any kernel object. When it ends - by exiting or being killed - every
//! handle is closed at once, so whoever was talking to it finds out.
//!
//! Its threads share all of that. A process ends when one of them calls
//! exit or breaks a rule, or when the last one ends by itself; its other
//! threads then end too, each the next time it heads for user mode, as
//! when the process is killed (`kill`).
```

`//!` lines are documentation for the module itself (the file), not for one item.

The way in is `enter_user`. It pushes the five values an interrupt would have pushed, clears every general register (so the program sees nothing left over from the kernel), and jumps to the common way out, `return_to_user`, which ends in `iretq`:

`kernel/kernel64/src/arch/x86_64/syscall.rs:355-390` (trimmed)
```rust
pub unsafe fn enter_user(entry: u64, stack: u64, first: u64, second: u64) -> ! {
    asm!(
        // Interrupts off until the `iretq` turns them on: after the
        // `swapgs` this is ring 0 with the program's GS, and an
        // interrupt taken then would run the kernel with it.
        "cli",
        "push {ss}",
        "push {rsp}",
        "push {rflags}",
        "push {cs}",
        "push {rip}",
        "xor eax, eax",
        "xor ebx, ebx",
        // ...
        "xor r15d, r15d",
        // The way out every return to a program takes (K94, K110).
        "jmp return_to_user",
        ss = const USER_DATA as u64,
        cs = const USER_CODE as u64,
        rflags = const INTERRUPTS_ON | 0x2, // bit 1 always reads as 1
        rsp = in(reg) stack,
        rip = in(reg) entry,
        in("rdi") first,
        in("rsi") second,
        options(noreturn),
    )
}
```

Rust notes:

- `-> !` means the function never returns. The CPU is in ring 3 after it; there is nothing to return to.
- `unsafe fn` means the caller must promise something the compiler cannot check (here: that `entry` and `stack` are in the right address space).
- `asm!` is inline assembly. `{ss}` and the others are named operands. `const` operands are numbers known when compiling. `in(reg) stack` asks the compiler to put `stack` in some register. `in("rdi") first` puts `first` in RDI exactly. `options(noreturn)` tells the compiler the assembly never falls through.

`first` and `second` arrive in RDI and RSI: the program's first function, `_start`, receives them as its two arguments (section 5).

Each thread has its own **kernel stack**. When a program makes a system call or is interrupted, the CPU must switch to that stack, never use the program's own. For interrupts the CPU reads it from the TSS (`TSS.RSP0`); for system calls, the entry code loads it from the CPU's own block. Both are set at every thread switch by `set_kernel_stack` (`arch/x86_64/syscall.rs:338-346`).

### Why this way

Entry 008 has no design table; these rows come from its text. Reasons marked "inferred" are mine.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The kernel half | The same upper 256 entries in every process, without USER | A separate kernel address space: every system call would switch page tables (TheTaaJ later added that as an option, K94, against CPU side channels) |
| Getting into ring 3 | A hand-built `iretq` frame | There is no other instruction for it |
| Registers at entry | All cleared | Left as they were: kernel values would leak to the program (inferred) |
| Freeing a process | Walk the lower half and free what it owned | Free everything mapped: shared or borrowed memory would be freed too |

### See it work

Every boot runs the user-mode self-test. Its line is printed at lines 64-69 of `kernel/kernel64/src/selftest/user.rs`:

```
[selftest] user: hello exited 42, ... exited 0, ... were killed; ... processes, nothing leaked
```

(The dots are numbers and names filled in at run time.) Entry 008's four test programs are `hello` (makes every call, including with bad pointers, and exits with 42), `spin` (loops with no system calls and must be preempted in ring 3), `peek` (reads kernel memory, must be killed by a page fault) and `cli` (runs a privileged instruction, must be killed by a general protection fault). The test runs them twice and then checks that the number of free memory frames is exactly what it was.

### Read more

- [008 User Mode: Ring 3 Processes, System Calls, ELF Loading](../docs/journal/008-user-mode.md)

---

## 2. System calls: `syscall` and `svc`

### The idea

A program in ring 3 cannot do anything outside its own memory. To print, read a file or start a thread, it must ask the kernel. A **system call** is that request. The CPU has a special instruction for it that jumps into the kernel at **one fixed address** the kernel chose, and switches to ring 0 at the same time. The program cannot choose where in the kernel it lands, so it cannot skip the kernel's checks.

On x86_64 the instruction is `syscall`. It is fast because it does very little:

- It saves the program's RIP (where to return) in RCX and its RFLAGS in R11.
- It loads the kernel's code segment from the STAR register and the entry address from LSTAR.
- It clears the flags named in FMASK, among them the interrupt flag.

It does **not** switch stacks. RSP still holds the program's stack pointer, which could point anywhere, even into the kernel. So the very first thing the kernel's entry code must do is load its own stack, with interrupts still off.

`sysretq` is the way back: it loads RIP from RCX and RFLAGS from R11, and goes to ring 3.

On AArch64 the instruction is `svc` (supervisor call). It raises an exception into EL1 (the kernel's level). Unlike x86, AArch64 has separate stack pointers for each level (SP_EL0 for programs, SP_EL1 for the kernel), so there is no dangerous moment on the wrong stack.

The **calling convention** is the agreement about where the call number and arguments go. TheTaaJ follows Linux's on x86_64: the number in RAX, arguments in RDI, RSI, RDX, R10, R8, R9, the result in RAX. (R10 instead of RCX, because `syscall` overwrites RCX.)

### An analogy

A counter with a single service window. You cannot walk into the back office; you fill in a numbered form (the call number and arguments), push it through the window, and wait. The clerk takes it in a room you cannot see, and pushes the answer back through the same window.

Where it stops: a clerk could refuse to read a form written in pencil. The kernel cannot refuse to look at what the program passes; it must check every value, because every value is chosen by a possibly hostile program.

### How TheTaaJ does it

At boot, each CPU programs the three registers:

`kernel/kernel64/src/arch/x86_64/syscall.rs:353-363`
```rust
pub unsafe fn init() {
    write_msr(EFER, read_msr(EFER) | EFER_SCE);
    // STAR[47:32]: the kernel CS (SS is CS + 8). STAR[63:48]: a base from
    // which sysret takes user SS = base + 8 and user CS = base + 16. The
    // GDT order (user data, then user code) exists to fit this.
    let user_base = u64::from(USER_DATA) - 8;
    write_msr(STAR, (user_base << 48) | (u64::from(KERNEL_CODE) << 32));
    write_msr(LSTAR, syscall_entry as *const () as u64);
    write_msr(FMASK, ENTRY_CLEARED_FLAGS);
    const _: () = assert!(USER_DATA + 8 == USER_CODE, "sysret needs user code right after user data");
}
```

`EFER_SCE` turns the `syscall` instruction on. The comment explains why the GDT's order was fixed back in chapter 03: `sysret` computes the user segments from one base by fixed offsets.

Rust note: `const _: () = assert!(...)` is checked by the compiler, not at run time. If someone reorders the GDT constants, the kernel does not build.

The entry code is assembly. Its first lines are the most delicate in the kernel:

`kernel/kernel64/src/arch/x86_64/syscall.rs:68-100` (trimmed)
```rust
global_asm!(
    // ...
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
    "    push qword ptr gs:[{user_rsp}]",
    "    push r11",
    "    push rcx",
    "    push rax",
    // ...
```

Step by step:

1. `swapgs` swaps the GS base register with a saved value. Now GS points at this CPU's own data block (chapter 03).
2. The program's RSP is saved in that block.
3. If the kernel runs with separate page tables for programs (K94, a defence against CPU side channels), CR3 is switched to the kernel's tables. RSP is used as a scratch register here: it holds nothing useful at this moment.
4. RSP is loaded with this thread's kernel stack.
5. The program's RSP, R11 (its flags), RCX (its return address), RAX and the other registers are pushed. They form a `SyscallFrame`.

Then a Rust function is called with a pointer to that frame:

`kernel/kernel64/src/arch/x86_64/syscall.rs:251-273`
```rust
extern "C" fn syscall_handler(frame: &mut SyscallFrame) -> u32 {
    let exit = if frame.rax == abi::call::SIGNAL_RETURN {
        // Every register from the context; then, as below, the end of a
        // system call - where another signal may be waiting.
        let context = frame.rdi;
        crate::signals::return_from(frame, context);
        crate::signals::on_return(frame);
        Exit::Iret
    } else {
        let args = [frame.rdi, frame.rsi, frame.rdx, frame.r10, frame.r8, frame.r9];
        frame.rax = crate::syscall::dispatch(frame.rax, args);
        crate::signals::deliver_pending(frame);
        Exit::Sysret
    };

    // `sysretq` to a non-canonical address faults - in ring 0, but on the
    // user's stack (a known x86 hazard). Never attempt it; nor `iretq`.
    if frame.rip >= abi::USER_END {
        crate::process::kill_current("returned to a kernel or non-canonical address");
    }
    frame.rflags = (frame.rflags & USER_FLAGS) | INTERRUPTS_ON;
    exit as u32
}
```

The six arguments are taken from the frame in the order of the convention, and `dispatch` returns the result, which is written back into the saved RAX. The return path pops the frame and, normally, uses `sysretq`. (Returning from a signal handler needs every register restored, so it uses `iretq` instead.)

The check on `frame.rip` guards a known x86 trap. If `sysretq` is given a "non-canonical" address (one in the hole between the lower and upper halves), the CPU faults **in ring 0**, but already on the user's stack. A program could use that to attack the kernel. So the kernel never tries: the process is killed instead.

`extern "C"` makes the function use the C calling convention, so the assembly knows where to put the argument (RDI).

On AArch64 the same work is done in the exception handler. The number is in x8, the arguments in x0-x5, the answer in x0:

`kernel/kernel64/src/arch/aarch64/vectors.rs:492-510` (trimmed)
```rust
    if vector == FROM_PROGRAM {
        // `svc`: the program asks for something. The number is in x8
        // and the arguments in x0 to x5; the answer goes back in x0.
        // Every other register returns as it came. (The saved address
        // is already that of the instruction after the `svc`.)
        if syndrome.class() == Syndrome::SYSTEM_CALL {
            // ...
            let args = [frame.x[0], frame.x[1], frame.x[2], frame.x[3], frame.x[4], frame.x[5]];
            frame.x[0] = crate::syscall::dispatch(frame.x[8], args);
            crate::signals::deliver_pending(frame);
            return;
        }
```

Both call the same `dispatch`, so every call behaves the same on both CPUs. `dispatch` turns interrupts on (a call may take a while, and the thread may be preempted like any other), then matches the number:

`kernel/kernel64/src/syscall.rs:17-40` (trimmed)
```rust
pub fn dispatch(number: u64, args: [u64; 6]) -> u64 {
    // The entry stub runs with interrupts off. A system call may take a
    // while (or sleep), so let the timer in - the thread is on its own
    // kernel stack and can be preempted like any other.
    arch::enable_interrupts();
    // ...
    let result = if refused {
        Err(Error::OutOfMemory)
    } else {
        match number {
            call::EXIT => process::exit_current(args[0] as i64),
            call::DEBUG_WRITE => debug_write(args[0], args[1]),
            call::ABI_VERSION => abi_version(args[0]),
            call::YIELD => {
                threads::yield_now();
                Ok(0)
            }
            // ...
```

and ends the same way for every call:

`kernel/kernel64/src/syscall.rs:174-189`
```rust
    // A call that woke a thread more important than this one, here on
    // this CPU (a futex, a channel), has asked this CPU to choose again:
    // it does so now, not at the next timer tick (journal entry 124).
    threads::preempt_if_asked();
    // A thread whose scheduling context's budget is spent waits here
    // for its next period (K97).
    threads::throttle_if_spent();
    // The way back to user mode: where a process someone asked to end,
    // ends. Every call comes through here - one that was waiting when
    // the kill came has just returned Interrupted - with nothing of the
    // kernel's left on the stack to lose.
    process::stop_if_killed();
    arch::disable_interrupts();
    crate::tracing::point(abi::trace::kind::SYSCALL_END, number);
    abi::encode(result)
}
```

This end is a checkpoint, used by chapter 05 (priorities, budgets) and by `kill` (section 7).

**Pointers from a program are never trusted.** A call such as `debug_write(pointer, length)` asks the kernel to read the program's memory. If the kernel simply followed the pointer, a program could pass a kernel address and have the kernel print its own secrets. So the kernel never dereferences a user pointer. It **translates** it by walking the process's own page tables, page by page, and requires each page to be mapped, user-accessible and, for a write, writable. Then it copies through its own mapping of physical memory. A kernel address fails "user-accessible"; an unmapped one fails "mapped". The program gets `BadAddress`.

**A fault in ring 3 kills the program, not the kernel.** A bad pointer or a privileged instruction in a program arrives at the same exception handler as a kernel bug. The handler checks one thing: was the CPU in ring 3? If so, the process is killed (exit code `KILLED`, -1000), its memory freed, the fault logged, and everything else carries on.

### Why this way

From entry 008's text (the "inferred" reasons are mine):

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Instruction | `syscall`/`sysretq` (and `svc` on AArch64) | `int 0x80`: slower, a full interrupt each time (inferred) |
| Convention | Linux's registers, R10 for the 4th argument | Another order: Linux's is familiar, and RCX is taken by `syscall` |
| Stack | Switched first thing, interrupts off | Using the user's stack: the program controls it |
| Results | One register; negative is an error | A second register for errors: one value is enough when no result is negative |
| User pointers | Translated through the process's tables, checked per page | Followed directly: a program could read kernel memory |
| A fault in ring 3 | Kills the process | A kernel panic: one bad program would stop the system |
| `sysret` to a bad address | Never attempted; the process is killed | Attempting it: the CPU faults in ring 0 on the user's stack |

### See it work

In the shell of a booted system (`make run64`, or the typed boot of `make boot64-test`, whose log is `build/serial64.log`):

```
run hello
run peek
```

The boot test expects `hello exited with code 42` and `peek was killed` (the `EXPECT_SHELL` patterns in the Makefile). `make boot64-test` takes several minutes, because it types a long list of commands into the shell; a comment in the Makefile mentions 7 minutes for this typed boot.

(`make fault64-test` is a different thing: it makes the **kernel** fault on purpose, a page fault, a double fault, an execute from a no-execute page and others, and checks how each is reported.)

### Read more

- [008 User Mode: Ring 3 Processes, System Calls, ELF Loading](../docs/journal/008-user-mode.md)

---

## 3. The ABI crate: one contract for both sides

### The idea

The kernel and every program must agree on call numbers, argument meanings, error codes and the layout of shared structures. If the two sides are compiled from separate copies of these numbers, the copies drift apart, and the bugs are strange. The cure is to write them **once**, in a library used by both. That set of agreements is the **ABI** (application binary interface) between the kernel and programs.

Errors also need a convention. A call returns one 64-bit number. TheTaaJ, like Linux, uses: zero or positive is a result, negative is an error code, negated.

### An analogy

A dictionary that both the writer and the reader use. If each had their own copy, typed by hand, one day a word would mean something different to each of them.

Where it stops: a dictionary does not break when a new word is added. A program built with a newer ABI than the kernel has may ask for calls that do not exist. TheTaaJ checks a version number at start (below).

### How TheTaaJ does it

The crate is `kernel/abi/`. Its header says what it is:

`kernel/abi/src/lib.rs:1-28` (trimmed)
```rust
//! The TheTaaJ system call interface: the contract between the kernel
//! and every user program.
//!
//! One crate, used by both sides, so the numbers cannot drift apart. It
//! holds only constants and plain types - no code that runs.
//!
//! The calling convention (x86_64), close to Linux's so it is familiar:
//!
//!   `syscall` instruction
//!   RAX        system call number
//!   RDI, RSI, RDX, R10, R8, R9   arguments 1-6 (R10, not RCX: the
//!              instruction itself overwrites RCX with the return address)
//!   RAX        result: >= 0 success, < 0 an `Error`, negated
//!   RCX, R11   destroyed (the CPU uses them); everything else preserved
//! // ...
//! A program starts with the handles its parent gave it - its startup
//! handles - and nothing else. They are numbered 1, 2, ... n, in the
//! order the parent listed them, with n in RDI. By convention handle 1
//! is the bootstrap channel, when there is one.
```

The call numbers are constants in a module `call`: for example `EXIT = 0`, `YIELD = 2`, `PROCESS_SPAWN = 13`, `PROCESS_WAIT = 14`, `MEMORY_CREATE = 15`, `PROCESS_LIST = 20`, `PROCESS_SPAWN_IMAGE = 21`, `PROCESS_KILL = 22`, `THREAD_CREATE = 26`, `CLOCK = 34`, `ABI_VERSION = 62`.

The errors are an enum with fixed numbers:

`kernel/abi/src/lib.rs:2296-2330` (trimmed)
```rust
pub enum Error {
    /// No system call has that number.
    UnknownCall = 1,
    /// An argument is out of range.
    InvalidArgument = 2,
    /// A pointer argument points at memory the process cannot access.
    BadAddress = 3,
    /// Not a handle in this process's table (never was, or closed).
    InvalidHandle = 4,
    /// The handle lacks a right the call needs.
    AccessDenied = 5,
    // ...
    /// A wait was cut short because the process is being ended. The
    /// process never sees it: it ends before the call returns.
    Interrupted = 14,
    /// The deadline came before what was waited for.
    TimedOut = 15,
    /// futex_wait: the value at the address was not the one expected.
    Changed = 16,
}
```

and two small functions pack and unpack a result:

`kernel/abi/src/lib.rs:2362-2379`
```rust
/// Packs a result into RAX.
pub fn encode(result: Result<u64, Error>) -> u64 {
    match result {
        Ok(value) => value,
        Err(error) => (-(error as i64)) as u64,
    }
}

/// Unpacks RAX.
pub fn decode(raw: u64) -> Result<u64, Error> {
    let signed = raw as i64;
    if signed < 0 {
        Err(Error::from_code(-signed).unwrap_or(Error::InvalidArgument))
    } else {
        Ok(raw)
    }
}
```

Rust notes: `as` converts between number types. `error as i64` gives the enum's number; `raw as i64` reinterprets the same 64 bits as signed. The kernel calls `encode` at the end of `dispatch`; programs call `decode` on what comes back. So on both sides the code works with `Result`, never with raw negative numbers.

The program side of a call is a few lines of inline assembly in the user runtime, `user/src/lib.rs`:

`user/src/lib.rs:81-96` (trimmed)
```rust
#[cfg(target_arch = "x86_64")]
#[inline(always)]
pub fn syscall6(number: u64, a: u64, b: u64, c: u64, d: u64, e: u64, f: u64) -> u64 {
    let result: u64;
    // SAFETY: the kernel validates every argument; the worst a bad one
    // does is return an error.
    unsafe {
        asm!("syscall",
             inlateout("rax") number => result,
             in("rdi") a, in("rsi") b, in("rdx") c, in("r10") d, in("r8") e, in("r9") f,
             out("rcx") _, out("r11") _,
             options(nostack));
    }
    result
}
```

`inlateout("rax") number => result` puts `number` in RAX before and reads `result` from RAX after. `out("rcx") _` tells the compiler that RCX is destroyed, so it must not keep anything there. The AArch64 version (`user/src/lib.rs:92-104`) is the same with `svc #0`, `x8` for the number and `x0` for the result.

`#[cfg(target_arch = "x86_64")]` compiles the function only for that CPU. There are two functions with the same name, one per architecture, and only one exists in each build.

**A version check.** `abi::SYSCALLS_VERSION` (line 518) is the version of the call set. The first thing a program does is tell the kernel which version it was built for (`ABI_VERSION`, call 62). A kernel that is too old refuses, and the program stops with a message instead of misbehaving (section 5 shows the code).

### Why this way

From entry 008, and the crate's own header:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the numbers live | One crate both sides depend on | Two copies: they drift apart |
| What is in it | Only constants and plain types, no code that runs | Kernel or runtime logic: the crate must stay a pure contract |
| Error encoding | Negative results, an enum with fixed numbers | A second return register for errors: one register is enough |
| A program built for newer calls | Refused at start by `ABI_VERSION` (K153) | Running anyway: calls would mean something else |

### See it work

`make kernel64-test` runs the host tests of the `abi` crate along with the kernel's (for example, the decoding of init's requests, section 8). For the ABI crate alone:

```
cd kernel/abi && cargo test
```

This is a small crate and takes seconds once built.

### Read more

- [008 User Mode: Ring 3 Processes, System Calls, ELF Loading](../docs/journal/008-user-mode.md)

---

## 4. Loading a program: ELF

### The idea

A program file says what to put where in memory. The standard format on Unix-like systems, and the one compilers produce, is **ELF** (Executable and Linkable Format). An ELF file is a header plus a list of **segments**: "these bytes of the file go at this address, this many bytes in memory, with these permissions (read, write, execute)". The header also gives the **entry point**: the address of the first instruction.

The file comes from a stranger. It may be broken, or made on purpose to crash the kernel. So every number in it must be checked before it is used.

### An analogy

A furniture delivery with an assembly plan. Before carrying anything in, you check the plan: every part fits through the door, no two parts go in the same spot, no wardrobe is planned to stand in the neighbour's flat.

Where it stops: a bad plan for furniture wastes an afternoon. A bad ELF file, if trusted, could make the kernel write anywhere in memory.

### How TheTaaJ does it

The parser is `elf.rs`. It only parses and checks; `process.rs` copies and maps. Its header lists the rules:

`kernel/kernel64/src/elf.rs:1-17`
```rust
//! Reading user programs: ELF64 executables, at a fixed address or
//! position-independent.
//!
//! A program file is untrusted input, possibly broken, possibly hostile,
//! so every number in it is checked before it is used: offsets stay
//! inside the file, segments stay inside user space and do not overlap,
//! sizes do not overflow. A bad file is an error, never a kernel crash.
//!
//! Two rules go beyond the format:
//!   - W^X: no segment may be both writable and executable. Memory that
//!     can be written and then run is how injected code runs; refusing
//!     it at load time closes that door for every program.
//!   - nothing below 64 KiB: page 0 stays unmapped so null pointers
//!     fault, with a margin for null + small offsets.
//!   - at most MEMORY_MAX in all: a few bytes of file can ask for
//!     gigabytes of zeroed memory, and loading it would take every frame
//!     the machine has before failing.
```

(The comment says "two rules" and then lists three; the third was added later.)

The lowest address is a constant, `pub const LOWEST_ADDRESS: u64 = 0x1_0000;` (`elf.rs:48`), which is 64 KiB. Here is the W^X check, inside the loop over segments:

`kernel/kernel64/src/elf.rs:520-528`
```rust
        let segment_align = u64_at(h, 48).max(1);
        if !segment_align.is_power_of_two() || segment_align > ALIGN_MAX {
            return Err(ElfError::BadAlignment);
        }
        align = align.max(segment_align);
        let (writable, executable) = (flags & PF_W != 0, flags & PF_X != 0);
        if writable && executable {
            return Err(ElfError::WritableAndExecutable);
        }
```

Each failure is a value of `ElfError` (`elf.rs:173-194`), never a panic.

Later entries extended the loader. The same header (`elf.rs:19-34`) describes them: a program may ask for its stack size; and a position-independent program (a static PIE, built for address randomization) may be placed anywhere, with the loader fixing its pointers. Programs that need a dynamic linker are refused: TheTaaJ has no shared libraries.

The program's file is read through `Source`, so a big program is read straight out of the memory object it came in, without one large copy (section 8 explains memory objects as the way a file reaches init).

**A library loaded later (shlib-8).** Since shlib-8, the loader also maps a *late image* into a running process: a library that `dlopen` asked for, which imaged linked against the process's own images. It is the only way code enters a process after its start. A process can never map memory executable itself. There are three calls:

| Call | What it does |
|---|---|
| `PROCESS_IMAGE` (82) | Returns a read-only handle to the process's image number k: 0 is the image it started from, then the late ones in the order they were mapped. libc sends these to imaged, which links the library against their symbols. |
| `PROCESS_MAP_IMAGE` (83) | Maps a late image and returns its load bias. |
| `MEMORY_MARK_LINKED` (84) | imaged marks an image it linked. Only the holder of the kernel's *linker* handle may do it. The kernel offers that handle to init, which gives it to imaged alone. Only a sealed object can be marked, so what was marked never changes. |

`PROCESS_MAP_IMAGE` maps only a marked image. A sealed object the process made itself, even a copy of a real library, is refused with `AccessDenied`. So late code comes only from the signed libraries imaged reads.

`elf::parse_late` checks the whole image before anything is mapped:
- the late image must be position-independent;
- no segment may be both writable and executable;
- its relocations may be RELATIVE, or TheTaaJ's own `R_TAAJ_IMAGE_BASE`, which means "the load bias of the process's image k, plus the addend" (k is in the symbol field, and must be below the process's image count);
- every relocation must be 8 aligned bytes inside a *writable* segment of this image. The kernel never writes a late image's code or constants, nor anything outside it.

One bad relocation refuses the whole image.

`process::map_image` then works in four steps:
1. It checks the image.
2. It takes a free place in the mapping area.
3. It makes the pages, with no lock held. Code and constants are the sealed object's own frames, shared. Every other page gets a frame of the process's own, charged to it, with the relocations written in.
4. It maps all the pages at once under the process's locks, and records the image's bias.

If any step fails, everything it made is given back, and the process is as it was. At most 32 images fit in a process. A late image is never unmapped: `MEMORY_UNMAP` refuses it, because dlclose unloads nothing. The design is in `docs/shared-libraries.md` §3k.

### Why this way

From entry 008:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Format | ELF64 | A format of TheTaaJ's own: compilers already produce ELF |
| Trust | Every number checked; a bad file is an error | Trusting the compiler: the file may not come from one |
| Writable and executable | Refused (W^X) | Allowed: that is how injected code runs |
| Low memory | Nothing below 64 KiB | Mapping page 0: a null pointer would not fault |
| Parser | Pure logic, host-tested (later with every truncation and bit flip of a good header, entry 015) | Tested only by booting |
| Code after the start (shlib-8) | Only an image imaged linked and marked, mapped by the kernel's own loader, every relocation checked first | libc mapping code itself (the process could then map anything); any sealed object (a process could build its own) |

### See it work

The ELF parser's host tests run with `make kernel64-test`. In a boot, every program you run passes through it; a broken file gives `NotExecutable` (error 13), which the shell reports.

### Read more

- [008 User Mode: Ring 3 Processes, System Calls, ELF Loading](../docs/journal/008-user-mode.md)

---

## 5. What a program is given: startup handles, flags and arguments

### The idea

On Unix, a new process inherits its parent's open files, its environment and its arguments, and can open any file by name (subject to permission checks later). TheTaaJ has no global anything. A process reaches kernel objects only through **handles** in its handle table (chapter 07). A program that was not given a handle to the file service has no files: there is nothing to look up and no name to guess.

So starting a program raises three questions:

1. **How does a program know which handle is which?** It starts with handles 1, 2, 3 ... but which one is the screen?
2. **How do arguments get in?** There is no `argv` on the stack; the kernel knows nothing about text.
3. **Who decides what a program gets?** This is a security question.

### An analogy

A new employee on their first day is handed a numbered set of keys and a note. The note says: "key 1 is the front door, key 2 is the storeroom". There is no master key and no list of doors on the wall: a door you have no key for is, for you, not there.

The analogy stops being accurate here: a key can be copied by a locksmith. A handle cannot be forged or guessed. The number 3 in one process means nothing in another.

### How TheTaaJ does it

**Startup handles and one argument (entry 016).** A new process gets `n` handles, numbered 1 to `n`, and one 64-bit **argument** from its starter. Both arrive in registers: `enter_user(entry, stack, count, argument)` (section 1) puts `count` in RDI and `argument` in RSI. The kernel does this in `process::start`:

`kernel/kernel64/src/process.rs:1521-1555` (trimmed)
```rust
pub fn start(loaded: &Loaded, handles: Vec<(Object, Rights)>, argument: u64) -> ThreadId {
    let process = &loaded.process;
    // ...
    let count = handles.len() as u64;
    // ...
    {
        let mut table = process.handles.lock();
        for (n, (object, rights)) in handles.into_iter().enumerate() {
            let handle = table.insert(object, rights).expect("a fresh table has room");
            debug_assert_eq!(handle, n as u64 + 1, "startup handles are 1..=n");
        }
    }
    let entry = loaded.entry;
    // The stack pointer as `_start` expects to find it, which is the
    // calling convention's business and so each CPU's own.
    let stack = process.stack.end - syscall::ENTRY_STACK_GAP;
    // The list stays locked until the thread is in it: a thread that
    // ended before it was listed would find no thread of its process,
    // and take itself for the last.
    let mut list = process.threads.lock();
    let thread = threads::spawn_in(Some(Arc::clone(process)), "user", move || {
        // SAFETY: this thread runs in `process`'s address space (the
        // switch loaded its CR3 and kernel stack), which maps both.
        unsafe { syscall::enter_user(entry, stack, count, argument) }
    });
    list.push(thread);
    thread
}
```

Rust note: `into_iter().enumerate()` walks the list and gives each item with its index. `into_iter` **consumes** the vector: each `(object, rights)` is moved into the table, not copied.

**The argument is a set of flags.** Each flag says "one more handle is present", and the handles come in the order of the flags' bits. Entry 016 began with three flags (STDOUT, ARGUMENTS, FILES). Today the set is larger: STDOUT, ARGUMENTS, SERVICES (the channel to the registry, which replaced FILES), DIRECTORY, STDIN, STDERR, KEYBOARD and SCREEN (two flags that bring no handle), DESCRIPTORS (section 9) and LOG. Two of them, verbatim:

`kernel/abi/src/lib.rs:1402-1418` (trimmed)
```rust
pub mod startup {
    /// Standard output: a channel to send what the program prints on,
    /// as `stream` messages. Whoever started the program decides what
    /// is at the other end - the screen, a file being written, another
    /// program - and the program prints the same way whichever it is.
    pub const STDOUT: u64 = 1 << 0;
    /// A channel holding the program's command line, in two messages.
    // ...
    pub const ARGUMENTS: u64 = 1 << 1;
```

Finding the handle of a flag is a count of the handle-bringing bits **below** it:

`kernel/abi/src/lib.rs:1501-1507`
```rust
    /// Which of the startup handles flag `flag` stands for (counting
    /// from 0), given the flags a program was started with - if it has
    /// that one at all. Handles come in the order of their flags' bits,
    /// and only the flags in HANDLES bring one.
    pub fn index(flags: u64, flag: u64) -> Option<u64> {
        (flags & flag != 0 && flag & HANDLES != 0).then(|| u64::from((flags & HANDLES & (flag - 1)).count_ones()))
    }
```

An example: a program started with ARGUMENTS and SERVICES, but no STDOUT. `flag - 1` for SERVICES (bit 2) is the mask of bits 0 and 1. Of those, only ARGUMENTS is set, so `count_ones()` is 1: the services channel is startup handle number 1 (counting from 0), which is handle 2.

Rust note: `bool::then(|| ...)` gives `Some(value)` if the bool is true and `None` otherwise. It is a compact "if".

Why flags and not a fixed layout ("handle 1 is always standard output")? Entry 016: most programs will not get everything. A fixed layout needs placeholder handles for the missing ones, and every new kind of handle would shift the numbering for every program ever written. With flags, an old program simply never asks about a flag it does not know.

**The program's side.** Every Rust program for TheTaaJ ends with `taaj::program!(main);`. The macro writes `_start`:

`user/src/lib.rs:1887-1895` (trimmed)
```rust
#[macro_export]
macro_rules! program {
    ($main:path) => {
        #[no_mangle]
        pub extern "C" fn _start(startup_handles: u64, argument: u64) -> ! {
            $crate::set_startup(startup_handles, argument);
            $crate::exit($main())
        }
    };
```

and `set_startup` stores the two values, then states the ABI version (section 3):

`user/src/lib.rs:1750-1767`
```rust
pub fn set_startup(count: u64, argument: u64) {
    STARTUP_HANDLES.store(count, Ordering::Relaxed);
    STARTUP_ARGUMENT.store(argument, Ordering::Relaxed);
    // The version of the system calls this program was built against
    // (K153), stated first. A kernel too old for it refuses: then nothing
    // the program does would mean what it meant.
    if abi::decode(syscall(call::ABI_VERSION, abi::SYSCALLS_VERSION, 0, 0)).is_err() {
        let _ = debug_write(b"this program was built for newer system calls than this kernel has\n");
        exit(-60);
    }
}
```

Rust notes:

- `macro_rules!` defines a macro: code that writes code. `$main:path` matches a path like `main` or `my::main`. `$crate` refers to the crate that defines the macro, wherever it is used.
- `#[no_mangle]` keeps the name `_start` as it is, so the linker finds it as the entry point.

The runtime then finds each handle with `flagged_handle(flag)` (`user/src/lib.rs:1210-1217`), which calls `abi::startup::index`. Programs call friendly functions like `taaj::arguments()` and never see the numbers.

**Arguments are a channel with a message in it.** The kernel moves two things between processes: bytes in messages, and handles. It does not know what an argument is. So init creates a channel, sends the text as a message, closes its own end, and gives the program the other end. A message already in a queue survives its sender closing, so the program finds it whenever it asks. No new system call was needed. (Today a second message carries the program's name and file, the C `argv[0]`; see the ARGUMENTS comment in `abi`.)

**Whose authority? The confused deputy (entry 016).** Only init holds the launcher handle that starts programs. The shell sends init a request. The obvious design was: the request says "start `cat`, and give it the files", and init, which holds a handle to everything, hands them over. Entry 016 calls this a security hole, the **confused deputy**: init would use its own, much larger authority for whoever asks. So init gives nothing of its own. The **shell** makes copies of its own handles (which needs the DUPLICATE and TRANSFER rights on them) and sends those copies with the request. init passes them on. A program can never get more than the process that asked for it already has.

The request format was `[kind] [flags] [name length] [name] [arguments]` in entry 016. Today it is `abi::init::Run`:

`kernel/abi/src/lib.rs:1316-1323`
```rust
    pub struct Run<'a> {
        pub kind: u8,
        pub flags: u8,
        pub name: &'a str,
        pub directory: &'a str,
        pub file: &'a str,
        pub arguments: &'a [u8],
    }
```

Rust note: `'a` is a **lifetime parameter**. `&'a str` borrows text from a buffer, and the compiler checks that a `Run` is never used after that buffer is gone. Decoding a request therefore copies nothing.

Entry 016 also recorded a trap. After init starts a program, the handles it passed on are gone from its table. Closing "all the handles that came with the request" afterwards would close their **numbers**, and a number freed is reused at once: the very next handle, the one to the new process, could have that number.

**Who decides what a program gets (entry 021).** Since entry 016 the shell gave every program the file service. Entry 021 asked who should decide, and answered: the holder of the authority. A program cannot ask for authority; a list in a file on the disk could be edited by any program with files. So the policy is in the shell: a short list of programs whose whole job is files, plus the user's explicit `with files COMMAND`. The program `given` shows what it was given.

Entry 021's second part: a client that waits for a service that is alive but stuck would wait for ever. `receive_until` waits only until a deadline; the file and disk clients wait at most `ANSWER_WAIT`, 500 ticks (5 seconds), and then report `the file service is not answering`. Because each request has its own reply channel, giving up is safe: a late answer goes to a channel nobody reads, and is closed.

### Why this way

From entries 016 and 021 (neither has a design table; the reasons are from their text):

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which handle is which | Flags, handles in the order of the bits (016) | A fixed layout: placeholders for what is missing, and every new kind shifts all numbers |
| Arguments | A channel holding a message (016) | A new kernel concept: the kernel does not need to know about text |
| Who supplies a program's handles | The asker, with copies of its own (016) | init, from its own: the confused deputy |
| Who decides who gets files | The holder, the shell, plus `with files` (021) | The program asking: no restriction. A list on the disk: editable by what it restrains |
| A stuck service | Wait with a deadline, 5 s (021) | Wait for ever: one stuck service froze the shell |
| Reply channels | One per request (021) | One shared: a late answer would be read as the next one's |

### See it work

The boot test (`make boot64-test`) types `given a b` and `with files given`, and expects:

```
given: the screen, no files
given: the screen, and the files (N of them), to read and to change
```

(`N` is a number; the Makefile's `EXPECT_GIVEN` matches it with a pattern.)

### Read more

- [016 Programs That Take Arguments and Use Files](../docs/journal/016-programs-with-arguments-and-files.md)
- [021 What a Program Is Given, and a Client That Does Not Wait Forever](../docs/journal/021-what-a-program-is-given.md)

---

## 6. Threads and the end of a process

### The idea

A process starts with one thread. It may create more (chapter 05 covers the scheduling). From the process's point of view, three questions matter:

- How is a new thread started in the same address space?
- When does the process end?
- What happens to the other threads when it does?

### An analogy

Several cooks in one kitchen. Any cook may close the restaurant. When one does, the others finish the dish in their hands only as far as is safe to stop, and then leave.

It stops being accurate in the "safe to stop": a thread does not finish its user-mode work. It stops at its next return to user mode, wherever its program was.

### How TheTaaJ does it

THREAD_CREATE (call 26) is handled by `process::create_thread` (`process.rs:1561-1587`, shown in full in chapter 05, section 7). It is very close to `start` above: it starts a kernel thread in the same process that jumps to user mode at the given entry and stack. The kernel checks that the addresses are in the lower half and the stack is aligned. It does not check that they are mapped: if not, the new thread faults and the process is killed, as for any fault. A process may have at most `THREADS_MAX`, 64, threads.

The process ends when any thread calls `exit` or breaks a rule. `end_current` does the work. The first thread to get there wins, by compare-and-swap on `ending`:

`kernel/kernel64/src/process.rs:1624-1663` (trimmed)
```rust
fn end_current(code: i64, how: core::fmt::Arguments) -> ! {
    if let Some(process) = current() {
        let me = threads::current();
        process.threads.lock().retain(|&thread| thread != me);
        // ...
        if process.ending.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok() {
            kprintln!("[process] {} {:?} {how}", process.pid, process.name);
            if process.pid == ESSENTIAL.load(Ordering::Acquire) {
                stop_the_system(&process.name, how);
            }
            stop_other_threads(&process);
            process.close_all_handles();
            // ...
            let notify = process.notify.lock().take().unwrap_or_default();
            for (watcher, signal) in notify {
                if let Some(watcher) = watcher.upgrade() {
                    send_signal(&watcher, signal);
                }
            }
            // Only now is the end seen: the code, then the wake-up (a
            // waker changes what the condition reads first).
            process.exit_code.store(code, Ordering::Release);
            EXITS.wake_all();
        }
    }
    threads::exit()
}
```

In order:

1. Log `[process] PID "name" how`.
2. If this is the **essential** process (the first one, section 10), stop the whole system: there is nothing left to run it.
3. Ask the other threads to stop (`stop_other_threads`, the same flag a kill sets, section 7).
4. Close every handle. Whoever was talking to this process now finds the channel closed.
5. Send SIGCHLD to whoever asked to be told. This happens **before** the exit code is published. Entry 105 found that the other order let a parent's `waitid` return before its signal handler ran.
6. Publish the exit code and wake everyone waiting for any process to end (`EXITS`).

Rust notes: `retain` keeps only the list items for which the closure returns true. `watcher.upgrade()` turns a **weak** reference (one that does not keep the target alive) into a strong one, if the target still exists. `core::fmt::Arguments` is a formatted message not yet turned into a string.

A parent waits with PROCESS_WAIT (call 14), on one or several process handles at once (`ipc.rs:1055-1083`). It sleeps on `EXITS` until one of them has an exit code, and returns which one and its code.

### Why this way

From entries 095 and 105 as described in the code (reasons partly inferred):

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who may end the process | Any thread; the first code wins (095) | Only the first thread: C's `exit` may be called from any thread |
| Other threads | Stopped by the kill flag at their next return to user mode (095) | An interrupt to their CPUs: the flag is already checked there |
| Order at the end | Signal first, then the exit code (105) | Code first: a parent's wait returned before its handler ran |
| The first process ending | Stops the system | Running on: nothing could start init again |

### See it work

The thread test (`make thread64-test`) types `threads exit` and `threads last`: one thread calls `exit` while others run, and the last thread ending by itself ends the process. The boot self-test's user line (section 1) checks that nothing leaks however a process ended.

### Read more

- [095 Threads in a program: pthreads for real, on every CPU](../docs/journal/095-threads.md)

---

## 7. Kill: ending a program from outside

### The idea

Stopping a program from outside sounds simple: stop scheduling its threads and free its memory. It is not. A thread of the target may be:

- **Computing in user mode.** Stopping it here is harmless.
- **In the middle of a system call.** It is running kernel code. It may hold a lock on a handle table, or have taken a handle out of one table and not yet put it into another.
- **Waiting** for a message, an interrupt or a time. It is on a wait queue, with references to kernel objects on its stack.

Stopping it in the second or third case would corrupt the kernel itself: a lock held for ever, a handle in no table, a channel never freed. So:

> A kill is a request. The target ends itself, at a point where it holds nothing of the kernel's.

That is the same rule Unix kernels follow for signals.

### An analogy

You cannot stop a surgeon mid-operation by switching off the lights. You send a message: "stop at the next safe point". The surgeon closes up and leaves.

Where it stops: a surgeon may decide the next safe point is in an hour. A thread's safe point is fixed by the kernel, and it comes within one tick (10 ms) for a computing thread.

### How TheTaaJ does it

There are exactly two places where a thread is about to return to user mode and holds nothing of the kernel's: **the end of a system call**, and **the end of an interrupt that arrived in user mode**. Both check a flag. The first is the end of `dispatch` (section 2: `process::stop_if_killed()`). The second is in the interrupt handler:

`kernel/kernel64/src/arch/x86_64/idt.rs:639-646`
```rust
        super::platform::handle_interrupt(vector as u8);
        // About to return to user mode - possibly long after the
        // interrupt, if it took the CPU away. A program that never
        // makes a system call still passes here on every timer tick: if
        // it has been asked to end meanwhile, this is where it does.
        if frame.cs & 3 == 3 {
            crate::signals::on_return(frame);
        }
```

`frame.cs & 3` is the privilege level the CPU was at when the interrupt came; 3 is user mode. `on_return` (`signals.rs:94-103`) waits for a debugger if one stopped the thread, waits out a spent budget (chapter 05), then calls `stop_if_killed`, then delivers signals.

The kill itself only sets the code and the flag, and wakes the threads:

`kernel/kernel64/src/process.rs:1740-1775` (trimmed)
```rust
/// Asks for `target` to be ended. It returns at once; the process ends
/// itself, soon.
/// // ...
/// How long it takes: a waiting thread ends the next time it runs; one
/// computing in user mode, at the next timer tick - 10 ms at most.
pub fn kill(target: &Arc<Process>) {
    kill_with(target, abi::STOPPED);
}

/// `kill`, ending the process with `code` - unless a kill is already
/// on its way, whose code stays.
fn kill_with(target: &Arc<Process>, code: i64) {
    if target.exit_code().is_some() {
        return; // already ended
    }
    if !target.kill_requested() {
        target.kill_code.store(code, Ordering::Release);
    }
    // The flag first (in `stop_other_threads`): a thread woken before
    // it was set would only go back to waiting.
    stop_other_threads(target);
}
```

and the checkpoint ends the process:

`kernel/kernel64/src/process.rs:1779-1793`
```rust
pub fn stop_if_killed() {
    // The code only - not the process: end_current never returns, so a
    // reference held across it would never be dropped, and the process
    // never freed.
    let code = current().filter(|process| process.kill_requested()).map(|process| process.kill_code.load(Ordering::Acquire));
    if let Some(code) = code {
        match code {
            abi::STOPPED => end_current(code, format_args!("stopped: killed by request")),
            _ => {
                let signal = abi::signal::of_exit_code(code).unwrap_or(0);
                end_current(code, format_args!("ended by signal {signal} ({})", abi::signal::name(signal)))
            }
        }
    }
}
```

The comment at the top of `stop_if_killed` is a good Rust lesson. `end_current` never returns (`-> !`). A reference to the process held across it would never be **dropped**, so its count would never reach zero, and the process would never be freed. So the function copies out only the code, and lets the reference go before calling.

Exit codes: `STOPPED` is -1001 (killed by request), `KILLED` is -1000 (killed by the kernel for breaking a rule), `NO_READER` -1002 (`kernel/abi/src/lib.rs:1562-1571`). Codes for signals are mapped by `abi::signal`.

**A waiting thread must give up its wait.** A thread waiting for a message is blocked. Waking it is easy, but every wait re-checks its condition when woken, finds no message, and waits again. So `wait_any` got a second way out (entry 017): it returns early when the process is being killed. Today it returns `Waited::Interrupted` (chapter 05, section 3). Each caller returns the error `Interrupted`. The program never sees it: the call returns to `dispatch`, which reaches the checkpoint, and the process ends there.

Why return an error instead of ending the thread right inside the wait? Because of what is on the stack. `receive` holds a reference to the channel while it waits. Returning normally lets Rust drop that reference as each function returns. Ending in place would leave the count one too high for ever. Entry 017 made the wait function `#[must_use]`, so the compiler refused to build until every caller handled the early return.

**Who may kill?** Authority is a right on a handle, so entry 017 added the KILL right. The handle a starter gets back for a new process carries it. There is no "kill by process ID": a number is not authority. The system call is short:

`kernel/kernel64/src/ipc.rs:1296-1303`
```rust
pub fn kill(handle: Handle) -> Result<u64, Error> {
    let target = match me()?.handles.lock().get(handle, Rights(rights::KILL))? {
        Object::Process(target) => Arc::clone(target),
        _ => return Err(Error::WrongType),
    };
    process::kill(&target);
    Ok(0)
}
```

**Ctrl+C.** The shell waits for either its program's end or a key. On Ctrl+C it ends the program. In entry 017 that was a kill; today it sends SIGINT, and the process ends "by signal 2 (SIGINT)" unless it handles the signal.

### Why this way

From entry 017's text (no design table there):

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How a process is ended | A request: a flag checked on the way to user mode | Destroying it from outside: locks held for ever, handles in no table |
| Where it is checked | The end of a system call, and the end of an interrupt from user mode | Anywhere else: the thread may hold kernel state |
| A waiting thread | Its wait returns early, the call returns `Interrupted` | Ending it inside the wait: references on its stack would leak |
| Making callers handle it | `#[must_use]` on the wait | Trusting each caller to remember |
| Codes | STOPPED -1001 for a request, KILLED -1000 for a broken rule | One code: the shell could not say which happened |
| Who may kill | Holders of a handle with the KILL right | Kill by PID: a number is not authority |

### See it work

Every boot prints (line 250 of `kernel/kernel64/src/selftest/user.rs`):

```
[selftest] kill: spinning, yielding, sleeping, waiting and not yet started - each stopped within 3 ticks; nothing leaked
```

The typed boot test (`make boot64-test`) runs `forever` in several ways (spinning, waiting, sleeping, yielding, in the background), stops them with Ctrl+C and with `kill`, and expects lines such as:

```
forever: spin until stopped
forever: wait until stopped
forever: sleep until stopped
^C
forever was stopped
```

and a kernel line `[process] N "forever" ended by signal 2 (SIGINT)` (with N the PID). `make kill64-test` has more cases, including a networked program.

### Read more

- [017 Kill: Ending a Program From Outside](../docs/journal/017-kill.md)

---

## 8. A program starts a program: posix_spawn and waitpid through init

### The idea

Unix starts programs with two calls: `fork` (copy this process) then `exec` (replace the copy with a new program). POSIX also has **`posix_spawn`**: one call that names the program, its arguments and its files, and starts it. Then the parent waits with `waitpid`, which returns a **status**: an exit code, or the signal that ended the child.

TheTaaJ cannot copy a process (there is no `fork`). And in TheTaaJ, only init may start programs. So a program that wants to start another (a compiler starting its linker, `make` starting the compiler) must ask init, the way the shell does.

### An analogy

In an office, only the HR department can hire. A team lead who needs a contractor sends HR a request with the job description and the keys the contractor should have, from the team lead's own key ring. HR hires, and sends the contractor's badge back to the team lead.

Where it stops: HR in TheTaaJ never adds any key of its own (section 5's confused deputy), and the team lead may only ask if they were given HR's address.

### How TheTaaJ does it

The C library's `posix_spawn` (`libc/src/spawn.rs`) does what the shell does. Its header summarises it:

`libc/src/spawn.rs:1-10`
```rust
//! Starting programs: `posix_spawn`, `posix_spawnp`, and waiting for
//! them - `waitpid`, `wait`, `wait4`.
//!
//! TheTaaJ starts a program as the shell does: this program reads the
//! file into a memory object (it has the files, init does not need
//! them) and asks init - the service "init" - to start it, handing down
//! some of its own handles: its standard output and error, and its
//! channel to the registry, so that the new program has the same names
//! as this one and no more. init gives it nothing of its own. A program
//! that was not given "init" cannot start another: EPERM.
```

So:

1. The parent reads the program's file into a **memory object** (MEMORY_CREATE). The kernel records on that object who made it; chapter 05, section 9, uses that to pass the parent's `nice` to the child (entry 130).
2. It looks up the service named "init" in its registry. If it was not given one, `posix_spawn` fails with EPERM:

`libc/src/spawn.rs:1259-1263`
```rust
    let Ok(init) = services.lookup("init") else {
        close_given(&given);
        standard.close();
        return Err(EPERM); // not given the right to start programs
    };
```

3. It sends a `Run` request (section 5) with copies of its handles, and with `REPLY` (0x80) added to the kind: one more handle, a channel of its own, on which init answers. Without that, two programs asking at once on the shared "init" channel could read each other's answers.
4. init loads the program from the memory object, starts it, and replies with a handle to the new process, which carries the KILL right.

The copies must be copyable again (a compiler's child may start its own child). So init gives a program its standard output, error and services with `SEND | DUPLICATE | TRANSFER` (entry 077). In entry 077's first try they had SEND only, and clang got `AccessDenied` when it passed them to `ld.lld`.

The shell gives a program the "init" service only on request: `with programs COMMAND`. A compiler must not start anything unless the person said so.

`waitpid` waits on the child's process handle and turns the exit code into a Unix status:

`libc/src/spawn.rs:1556-1567`
```rust
fn status_of(code: i64) -> c_int {
    match code {
        abi::KILLED => 11,
        abi::STOPPED => 9,
        abi::NO_READER => 13,
        code => match abi::signal::of_exit_code(code) {
            Some(signal) => signal as c_int,
            None => ((code & 0xff) as c_int) << 8,
        },
    }
}
```

A normal exit becomes `code << 8`, which is what C's `WIFEXITED` and `WEXITSTATUS` expect. A process the kernel killed looks like SIGSEGV (11), one stopped by request like SIGKILL (9), one that wrote to a closed pipe like SIGPIPE (13). Entry 077 had a test that did not catch a missing shift at first; it now counts two lines of clang's output to be sure.

`waitpid` itself (`libc/src/spawn.rs:1288-1313`) keeps a list of children, waits with `taaj::wait_any` (PROCESS_WAIT) on all that match, and supports `WNOHANG` (option 1) with a zero deadline.

### Why this way

From entry 077:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How a program starts another | `posix_spawn`: the whole request in one call | `fork` + `exec`: a process here cannot copy itself, and LLVM uses `posix_spawn` when it has one |
| Who starts it | init, asked the way the shell asks | A kernel call: init already reads files into processes, hands out handles and logs; one way in |
| Who may | Whoever was given the `init` service (`with programs`) | Every program: a program that compiles must not start anything unless the person said so |
| Where init replies | On a channel the asker sends with the request, when it asks so | On the service channel: two programs asking at once could swap replies |
| What the child gets | stdout, stderr, the parent's services, its own file and arguments | Standard input too: two readers of one keyboard or pipe |
| clang's link job | `TaajLinker`: ld.lld with the build's kind of options and `-lc` | The generic GNU job: it asks for `crt1.o`, `-lgcc` and a dynamic linker TheTaaJ does not have |
| The exit status | Unix's encoding (`code << 8`, or a signal number) | The code as it is: every `WIFEXITED` in C code would be wrong |

(Since entry 077 the child also gets its environment and, through section 9, its other descriptors.)

### See it work

```
make clang64-test
```

This needs the LLVM build (it is heavy and slow). It types, among others, `with programs clang @cflags @lflags libc/programs/chello.c lib/libc.a -o bin/chello2` and expects init's log line `[init] started /ld.lld for a program, from a file`, then both programs ending with code 0. It also checks that `with files clang ...` (no "init" service) gives `clang: error: unable to execute command: posix_spawn failed: not permitted`. The built `bin/chello2` must be byte for byte the same as the one built on the development machine.

### Read more

- [077 A program starts a program: `clang x.c -o x` on TheTaaJ](../docs/journal/077-a-program-starts-a-program.md)

---

## 9. Descriptors for a child

### The idea

On Unix, a child inherits every open **file descriptor** of its parent, except those marked **close-on-exec**. Shell scripts depend on this: `exec 3< file` opens descriptor 3, and every command after it can read from 3. Programs pass a pipe's end to a child by number.

TheTaaJ has no `fork`, and a child gets only the handles it is given. So "inheriting descriptors" must be done explicitly: the parent describes each descriptor and sends it along.

### An analogy

Handing over a desk to a colleague: you leave a list, "drawer 3: the Smith file, I am on page 12; drawer 4: the outgoing mail tray". The colleague sets up their own desk from the list.

Where it stops: two people reading the same paper file both move one bookmark. In TheTaaJ, a duplicated descriptor shares its offset with the original (POSIX `dup`), but a child continues from where the parent had got to and moves on by itself.

### How TheTaaJ does it

There are not enough startup handles for one per descriptor (entry 092 counted 8 allowed and 7 used; 16 are allowed since K204, still far fewer than a program's descriptors). So all descriptors 3 and up travel on **one** channel, as one message each, flagged by `startup::DESCRIPTORS`. The format is in the ABI crate:

`kernel/abi/src/lib.rs:1509-1518`
```rust
/// A program's descriptors beyond 0, 1 and 2, as its parent hands them
/// down (startup::DESCRIPTORS): one message per descriptor, on a
/// channel the parent fills and closes before the child starts.
///
///   [descriptor] [FILE] [flags, 4 bytes] [offset, 8 bytes] [path]
///                             + one handle: the file's own channel
///   [descriptor] [READ]       + one handle: a stream to read from
///   [descriptor] [WRITE]      + one handle: a stream to write to
///   [0]          [MOUNT] [path] + one handle: a directory, mounted
```

In entry 092 a file travelled by name, offset and flags, and the child opened it again itself. Since J60 a file also brings its own channel to the file service, which stays that file through renames and removals. A pipe's end travels as the handle itself. MOUNT lines carry the parent's mounts (chapter 10).

libc fills this channel in `posix_spawn` with every descriptor not marked close-on-exec, and the child's libc reads it at start into its own descriptor table. init only passes the channel on (the `DESCRIPTORS` bit, 0x20, in a `Run`'s kind).

Entry 092 also made the shell use the same machinery: here-documents (`cat <<EOF`), `exec 3< file`, redirections of built-in commands, and `exec cmd`.

### Why this way

From entry 092's table, trimmed to the rows about processes:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What a child gets | Every descriptor without close-on-exec, as Unix's exec | Only 0–2 plus what file actions name: simpler, but `exec 3<` scripts and every program that hands a pipe by number would not work |
| How a file at 3+ travels | By name, offset and flags; the child opens it itself | A stream from fs, as for 0–2: a stream goes one way and has no offset, so `lseek` and `<>` would break |
| How descriptors travel | One channel, one message per descriptor, handles inside | One startup handle per descriptor: the kernel allowed 8 startup handles (16 since K204) and 7 are used |
| The library's own pipes | Close-on-exec, the meant end given by `dup2` | Closing them in each child: there is no fork, so the child cannot close what it never knew it had |
| `dup` and offsets | Shared (`Rc<RefCell<File>>`), as POSIX says | A copy each: simpler, but `read <&3` twice reads the same line |
| `exec cmd` | Run `cmd`, wait, exit with its status | Replacing the process: TheTaaJ starts programs fresh and has no exec |

The other rows of entry 092's table are about the shell (built-ins with redirections, `>` in the shell, here-documents); chapter 11 covers them.

Rust note on the `dup` row: `Rc<RefCell<File>>` is a single-threaded shared, mutable value. `Rc` lets two descriptors own the same `File`; `RefCell` lets either change its offset, with the borrow rules checked at run time.

### See it work

```
make pipe64-test
```

Entry 092 raised the C test program `pipes.c` from 82 to 102 checks, covering descriptors passed to children. Its testing note quotes the result line:

```
pipes on TheTaaJ (x86_64): 102 checks ... passed; sh ran a list and a script with if, for, while read, case, a function, exec 3< and a here-document
```

(`...` is in the journal's quote.) `make aarch64-pipe-test` runs the same on AArch64.

### Read more

- [092 Descriptors for a child: inheritance, close-on-exec, here-documents and `exec`](../docs/journal/092-descriptors-for-a-child.md)

---

## 10. The first process: keeper, then init

### The idea

Every system needs a first process. On Unix it is `init`, PID 1: it starts everything else, and if it dies the kernel panics. TheTaaJ's init supervises every service and restarts the ones that fail. But what restarts init?

A **supervision tree** answers that: each supervisor is watched by one above it, and the top one is as small as possible, so there is little in it to fail.

### An analogy

A building's caretaker (init) fixes everything that breaks. The night watchman (keeper) does almost nothing but has the master copies of the caretaker's keys. If the caretaker falls ill, the watchman calls a new one and hands over the keys, and the building keeps running.

Where it stops: a new caretaker would walk around to see what is there. A new init does not discover anything: keeper gives it back, by name, every handle the old init asked it to keep.

### How TheTaaJ does it

The kernel starts only one process: **keeper** (entry 299, K147). It gives keeper the launcher (the right to start programs), the keyboard or serial interrupt, device registers, the kernel's channel of device messages, and the system handle. Then it marks keeper essential: if keeper ends, the system stops.

`kernel/kernel64/src/main.rs:637-649` (trimmed)
```rust
    // keeper's (K147): init's handles, which it hands each init it
    // starts - the launcher with the right to do that.
    let handles = alloc::vec![
        (Object::Launcher, Rights(abi::rights::DUPLICATE | abi::rights::TRANSFER)),
        (Object::Interrupt(line), Rights::ALL),
        (Object::Memory(alloc::sync::Arc::new(registers)), Rights::ALL),
        (from_kernel, Rights(abi::rights::RECEIVE)),
        (Object::System, Rights::ALL),
    ];
    alarms::start();
    let (keeper, _) = process::spawn("keeper", programs::KEEPER, handles).expect("starting keeper");
    process::set_essential(&keeper);
```

keeper's own header lists what it does:

`user/src/bin/keeper.rs:1-20`
```rust
//! keeper - the first process (K147): it starts init, keeps what init
//! must find again, and starts init again when it ends.
//!
//! init supervises every service and restarts the ones that fail; until
//! now nothing restarted init, and the kernel stopped the system when it
//! ended. keeper is the supervisor of that supervisor, and does as
//! little as it can, so that there is little in it to fail:
//!
//! - It takes the kernel's handles - the launcher, the keyboard's or
//!   the serial port's, the system - and reads every message on the
//!   kernel's channel of devices once, keeping each.
//! - It starts init with copies of those handles, a fresh channel on
//!   which the kept device messages are sent again (init reads them as
//!   it read the kernel's), and a channel to keeper, its last handle.
//! - On that channel init keeps, by name, every handle a new init must
//!   find again (abi::keeper): its channels, the services' processes.
//!   keeper holds them, so they do not close when init's do.
//! - When init ends, keeper starts it again - five times in a minute at
//!   most; after that it ends too, and the kernel stops the system, as
//!   it did when init ended.
```

The limit is a constant, `const RESTARTS_MAX: usize = 5;` (`keeper.rs:42`), over a window of `60 * 100` ticks, one minute.

A new init **adopts** the services that are still running instead of restarting them: their processes and channels were kept with keeper. Otherwise every open file and every program in the shell would be lost with them.

Because the kernel starts keeper with no starter, keeper's priority ceiling is the highest (`process.rs:1439`: `if current().is_none() { abi::sched::HIGHEST } else { abi::sched::DEFAULT }`). keeper passes it to init, which needs it to give services their priorities (chapter 05, section 9). Entry 299's bugs: a process handle could not be duplicated before (keeper must hold copies), and keeper first gave init too low a ceiling.

`service restart init` asks init to end so that keeper starts the next one.

### Why this way

From entry 299:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who restarts init | keeper, a first process that does nothing else | init and the registry watching each other: either one ending loses what the other needs, and the registry would need launch rights it should not have |
| How a new init gets its devices | keeper keeps the kernel's messages and sends them again | The kernel sending them again: the kernel keeps nothing, by design |
| What a new init keeps using | Everything it makes, kept by name with keeper, taken back | Making new channels: every service and client holds the old ones |
| DMA | Kept with its address | Asked for again: a device may still be writing the old memory, and each device has a limit |
| Services already running | Adopted | Restarted: the shell's programs and every open file would go with them |
| Rights of keeper's copies | Found out per handle (`taaj::rights_of`: a copy with one right succeeds only if the handle has it) and copied with exactly those | Copying with every right: fails for a handle that lacks one. A new system call to ask: not needed for this |

### See it work

The typed boot test (`make boot64-test`) types `service restart init` and expects, in order (the Makefile's `EXPECT_KEEPER`):

```
init is starting again
[init] asked to start again: ending
[keeper] init ended (code 0) - starting it again
[init] started again: taking back what the last one kept
[init] adopted, still running: registry ...shell
shell running
```

(The `...` stands for the list of services between; the test matches it with a pattern.) After that the shell still works, with its programs and files.

### Read more

- [299 init started again: keeper, the first process](../docs/journal/299-services-4.md)

---

## 11. Watching processes: CPU time, ps and handles

### The idea

A system needs to show what is running: each process's ID, name, state, how much CPU it has used, and how much of the kernel it holds. These numbers are also how bugs are found: a process whose handle count keeps growing is leaking.

### An analogy

The departures board at a station: each train's number, destination, status. It does not run the trains; it only shows them.

Where it stops: a departures board is public. In TheTaaJ, reading the list needs the **system** handle, which only some programs are given.

### How TheTaaJ does it

The kernel fills one `ProcessEntry` per process for PROCESS_LIST (call 20):

`kernel/abi/src/lib.rs:1923-1945` (trimmed)
```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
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
    pub memory: u64,
    /// Its threads that have not ended.
    pub threads: u64,
    /// The handles it holds.
    pub handles: u64,
}

impl ProcessEntry {
    pub const WORDS: usize = 8;
    // ...
```

It travels as 8 words. `cpu_ns` came with entry 114; `handles` was already counted for `top` and was shown by `ps` from entry 173.

**CPU time (entry 114)** is counted exactly at every switch and tick (chapter 05, section 8). A program asks for its own with the CLOCK call and clock `PROCESS_CPU` (2). The kernel adds the time the current thread has run since its last switch, so the answer is exact to the moment:

`kernel/kernel64/src/threads.rs:623-635`
```rust
pub fn process_cpu_ns() -> Option<u64> {
    let were_enabled = arch::disable_interrupts();
    let cpu = arch::cpu();
    let now = crate::clock::monotonic();
    // SAFETY: as in `charge`.
    let answer = unsafe { (*here()).process.as_ref() }.map(|process| {
        let since = RUNNING_SINCE[cpu].load(Ordering::Relaxed);
        let running = if since != 0 && now > since { now - since } else { 0 };
        process.cpu_ns() + running
    });
    arch::restore_interrupts(were_enabled);
    answer
}
```

C's `clock()` and `clock_gettime(CLOCK_PROCESS_CPUTIME_ID)` use it.

**ps** is a shell command. It prints one line per process:

`user/src/bin/shell.rs:1917-1934` (trimmed)
```rust
        self.write(b"  PID  NAME        STATE           CPU  HANDLES\n");
        for entry in &entries[..total.min(entries.len())] {
            let state = match entry.exit_code {
                None => alloc::string::String::from("running"),
                Some(code) => alloc::format!("ended ({code})"),
            };
            let millis = entry.cpu_ns / 1_000_000;
            say!(
                self,
                "{:>5}  {:<10}  {:<12}  {:>3}.{:03} s  {:>7}\n",
                entry.pid,
                entry.name(),
                state,
                millis / 1000,
                millis % 1000,
                entry.handles
            );
        }
```

Rust notes: in a format string, `{:>5}` right-aligns in 5 characters, `{:<10}` left-aligns in 10, `{:03}` pads with zeros to 3 digits. `&entries[..n]` is a slice of the first `n` items; `total.min(entries.len())` keeps it inside the array.

Entry 173's sample:

```
  PID  NAME        STATE           CPU  HANDLES
   35  init        running         0.015 s       79
   36  registry    running         0.007 s       20
```

The HANDLES column exists for a reason. Some boot test failures showed more channels at the end than at the start, in one run of ten. The totals said "something grew", not who. So entry 173 added the column, and `check-boot.sh` now prints the first and last `ps` tables, one after the other, when the totals differ.

### Why this way

From entries 114 and 173:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| CPU time | Exact, per process, one more `ProcessEntry` word (114) | Tick sampling: short runs are never counted |
| Reading one's own | A third clock in CLOCK (114) | A new call |
| Who holds what | A HANDLES column (173) | Totals only: a failure seen once in ten runs cannot be chased |
| When to print tables | Both, only when the totals differ (173) | Always: the logs would be long for nothing (inferred) |

### See it work

The boot test types `ps > procs` and checks (`EXPECT_SHELL` in the Makefile) for `PID  NAME` and a line matching `init +running +[0-9]+\.[0-9]{3} s`. By hand, in a booted system:

```
cprimes 24000000 &
ps
```

shows `cprimes`'s CPU time growing between two `ps`.

### Read more

- [114 CPU time: what each process has used](../docs/journal/114-cpu-time.md)
- [173 Whose handles: `ps` shows them, and the boot tests print both tables](../docs/journal/173-ps-handles.md)

---

## 12. /proc, briefly

On Linux, `/proc` is a directory of files the kernel makes up on demand: one directory per process, plus files like `/proc/meminfo`. In TheTaaJ the kernel serves no files at all. `/proc` is a user-space service, `proc` (J66), which asks the kernel through the same system handle `ps` uses, and answers with the ordinary file protocol:

`user/src/bin/proc.rs:1-13`
```rust
//! proc - /proc's service (J66): what the kernel says about the machine
//! and its processes, as files any program given it can read.
//!
//! Startup handles, from init:
//!   1  the request channel (receive only): the file protocol, as fs
//!      speaks it. One channel: nothing here can be changed, whoever
//!      asks.
//!   2  the system handle: with it the kernel answers system_info and
//!      process_list - looking, never touching (the shell's `ps`, `mem`
//!      and `uptime` hold the same).
//!
//! The files are the `fileserver` crate's ProcStore, tested on the host
//! with made-up numbers; the request loop is fs's (common/serve.rs).
```

So a C program that reads `/proc/self/...` works, but only if it was given the proc service, like any other file system. The files and the protocol are in [Storage and file systems](10-storage-and-file-systems.md).

---

## Summary

- A process is an address space (the lower half is its own, the upper half is the kernel without the USER bit), its threads, and a handle table.
- The kernel enters ring 3 by building an interrupt frame by hand and returning with `iretq`.
- System calls use `syscall`/`sysretq` on x86_64 (number in RAX, arguments in RDI, RSI, RDX, R10, R8, R9) and `svc` on AArch64 (number in x8, arguments in x0-x5). The first instructions switch to the kernel stack. Both architectures call the same `dispatch`.
- The `abi` crate holds the numbers, errors and shared structures, once, for both sides. Errors are negative results; `encode` and `decode` turn them into `Result`. A program states its ABI version first.
- User pointers are translated through the process's own page tables and checked per page. A fault in ring 3 kills the process, never the kernel.
- ELF files are checked number by number. W^X and nothing below 64 KiB go beyond the format.
- A program gets handles 1 to n and one argument of flags; each flag's handle is found by counting the bits below it. Arguments arrive as messages on a channel.
- A program's handles come from whoever asked for it, as copies: init adds nothing of its own (the confused deputy).
- The first thread to exit decides the process's code. The end closes every handle, signals watchers, then publishes the code.
- A kill is a request: a flag checked at the end of a system call and of an interrupt from user mode. Waits return `Interrupted` so that references are dropped on the way out. Killing needs the KILL right.
- `posix_spawn` reads the file into a memory object and asks the "init" service, with a reply channel of its own. `waitpid` turns codes into Unix statuses. There is no `fork`.
- Descriptors 3 and up travel to a child on one channel, a message each.
- keeper is the first process. It starts init, keeps init's handles, restarts it at most 5 times a minute, and the new init adopts the running services.
- `ps` shows PID, name, state, exact CPU time and handles. `/proc` is a user-space service.

## Glossary

- **ABI**: application binary interface; the numbers, registers and layouts that kernel and programs agree on.
- **Address space**: the set of virtual addresses a process can use, defined by its page tables.
- **Canonical address**: an x86_64 address whose top bits are all copies of bit 47; others fault.
- **Close-on-exec**: a descriptor flag meaning "do not pass this to a child".
- **Confused deputy**: a privileged program tricked into using its own authority for someone else.
- **Descriptor**: a C program's small number for an open file or pipe end.
- **ELF**: Executable and Linkable Format, the program file format.
- **Entry point**: the address of a program's first instruction (`_start`).
- **Essential process**: the process whose end stops the system (keeper).
- **Exit code**: the number a process ends with; negative codes mean killed or stopped.
- **Handle**: a process's number for a kernel object it may use, with rights.
- **init**: the process that starts and supervises every service and every program.
- **keeper**: the first process; it starts init and starts it again.
- **Kill request**: a flag that makes a process end itself at its next return to user mode.
- **Memory object**: a kernel object holding pages, used here to carry a program's file to init.
- **posix_spawn**: the POSIX call that starts a program in one step.
- **Process**: an address space, its threads and its handle table.
- **Ring**: an x86 privilege level; 0 is the kernel, 3 is programs.
- **Startup flags**: the argument that says which startup handles a program was given.
- **Startup handles**: the handles a program starts with, numbered 1 to n.
- **svc**: AArch64's system call instruction.
- **syscall / sysretq**: x86_64's instructions into and out of the kernel for a system call.
- **System call**: a program's request to the kernel, through one fixed entry.
- **TSS.RSP0**: the kernel stack pointer the x86 CPU loads on an interrupt from ring 3.
- **User pointer**: an address a program passes; the kernel never follows it directly.
- **W^X**: "write xor execute"; no memory both writable and executable.
- **waitpid**: the POSIX call that waits for a child and returns its status.
