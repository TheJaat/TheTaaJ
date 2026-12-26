# 12. The C Library

This chapter is about TheTaaJ's C library: the file `libc.a` that every C program on TheTaaJ is linked with. It starts with the smallest question (who calls `main`?) and ends with time zones, complex numbers and the last bit of a `long double`. On the way it covers `malloc`, `printf`, file descriptors and `FILE` streams, starting other programs, pipes, `poll`, random numbers, the conformance suite that measures the library, and the many smaller headers that were added to make that number go up.

Read [01-overview](01-overview.md) first for the shape of the system, [06-processes-and-system-calls](06-processes-and-system-calls.md) for how a program is started and what a system call is, and [07-ipc-and-capabilities](07-ipc-and-capabilities.md) for channels and handles: almost everything the C library does is a message on a channel. [10-storage-and-file-systems](10-storage-and-file-systems.md) explains the file service that `open` and `read` talk to. [04-memory](04-memory.md) explains the memory calls under `malloc` and `mmap`. The compilers that use this library on TheTaaJ itself (TCC, clang, rustc) are in [13-toolchains-and-self-hosting](13-toolchains-and-self-hosting.md).

A word on names: the journal numbers its work items (for example J88 or K26). This chapter mentions an item's name only where the code or journal uses it, so that you can search for it.

---

## What a C library is

### The idea

A C program assumes many things that are not part of the C language. Take the smallest one:

```c
int main(int argc, char **argv)
{
    write(1, "Hello from C\n", 13);
    return 0;
}
```

It assumes that somebody calls `main` with a count and an array of strings, that a function called `write` exists and that descriptor 1 means "my output", and that returning from `main` ends the program with that number as its exit code. None of that is C. It is provided by a **C library** (libc): a file of compiled functions with agreed names, which the compiler and linker join to the program.

Three tools meet here:

- A **header** (`unistd.h`) is a promise: "a function called `write` exists, and takes these arguments". The compiler only needs the promise.
- A **library** (`libc.a`) is the delivery: the compiled function itself.
- The **linker** joins the program's object file to the library and checks that every promise was kept. A missing function is a link error, "undefined symbol".

A C library is therefore not "C's standard functions" in the abstract. It is **the adapter between what C programs assume and what one particular operating system offers**. Linux's glibc and musl, FreeBSD's libc and Windows' CRT all implement nearly the same list of functions, each on a different kernel.

Two words are used all through this chapter:

- **Calling convention**: the rules for how a function receives its arguments and returns its result (which registers, which order, who cleans up). On x86_64 the C convention (the System V ABI) puts the first arguments in `rdi`, `rsi`, `rdx`, `rcx`, `r8`, `r9` and the result in `rax`. On AArch64 they go in `x0` to `x7`.
- **Symbol**: a name in an object file, attached to a function or variable. The linker matches symbols by name only. It does not know or care what language produced them.

### An analogy

A C library is like a travel adapter plug. The program is a device built for one standard socket (POSIX and the C standard). Every country (operating system) has its own wall socket. The adapter has the standard socket on one side and the local wall's shape on the other. The analogy stops being accurate quickly: a real adapter just passes current through, while a C library does real work of its own (buffering, formatting, memory management) that the wall knows nothing about.

### How TheTaaJ does it

TheTaaJ's C library is written mostly in **Rust**, with C names on it, and partly in **C**. The top of `libc/src/lib.rs` says why:

`libc/src/lib.rs:8-19`
```rust
//! It is written in Rust, and that is less odd than it sounds. What a
//! C library *is*, to the linker, is a file of machine code with
//! functions in it under agreed names, following the C calling
//! convention. `#[no_mangle] pub extern "C" fn write(...)` makes exactly
//! such a function. The C compiler never knows what language it was.
//!
//! The reason to do it this way: everything a C program needs done -
//! finding its arguments, writing to standard output whether that is a
//! screen, a file or a pipe, and later asking the registry for the file
//! service and speaking its protocol - the `taaj` runtime already does,
//! for the Rust programs. A libc in C would be all of that a second
//! time. Here it is the same code, with C names on it.
```

Two Rust features make a Rust function into a C one:

- `extern "C"` tells the Rust compiler to use the C calling convention for this function. Rust's own convention is unspecified and may differ.
- `#[no_mangle]` tells it to put the plain name (`write`) in the object file. Normally Rust **mangles** names (something like `_ZN4taaj5write17h3f...E`) so that two functions called `write` in different modules do not collide. C has no modules, so the name must be the plain one.

The library is two halves that call each other. The Rust half is in `libc/src/` (descriptors, memory, processes, threads, the shell's language); the C half is in `libc/c/` (formatting, streams, maths, time). `lib.rs` lists every file with one line about it; for example:

`libc/src/lib.rs:49-58`
```rust
//! The C half, in `c/`, for what C does that stable Rust will not
//! define - a function taking any number of arguments - and what is
//! plainest in C:
//!
//! | File | What |
//! |---|---|
//! | `format.c`, `stdio.c` | `printf` and its relations; streams, their buffers, `fopen`, `fgets` |
//! | `scan.c` | `sscanf` |
//! | `fcntl.c` | `open` and `fcntl`, for their three dots |
//! | `stdlib.c`, `float.c` | text into numbers, `qsort`, `bsearch`; `strtod` around `system.rs` |
```

The rule of thumb that came out of the journal is "Rust core, C on top". Anything that talks to the system (descriptors, processes, memory) is Rust, because the `taaj` runtime crate already speaks every protocol. Anything that is pure computation and is easiest in C, or that needs C's `...` (variadic arguments), is C. A bonus of the C half: pure C can be compiled for the Linux host and compared, function by function, with glibc. That is how most of it is tested (see "See it work" sections below).

The crate is built as a **static library**. Its `Cargo.toml` asks for `crate-type = ["staticlib"]`, which makes cargo produce an archive of object files (`libc.a`). The Makefile then compiles `libc/c/*.c` with clang and adds those objects to a copy of the archive, `build/c/libc.a`. Because there is no dynamic loader on TheTaaJ, every program carries its own copy of the parts of the library it uses.

The directory layout:

```
libc/
  src/        the Rust half: lib.rs (_start, exit), memory.rs (malloc), descriptors.rs,
              spawn.rs, pipes.rs, poll.rs, threads.rs, random.rs, stack.rs, sh.rs, ...
  c/          the C half: format.c (printf), stdio.c (FILE), scan.c (scanf), float.c,
              math.c, libm/ (musl's maths), musl/ (musl's string, wide, regex, iconv),
              time.c, fenv.c, temp.c, wide.c, threads.c, syslog.c, ioctl.c, ...
              and *_test.c: host tests of the C half against glibc
  include/    the headers a C program includes (stdio.h, stdlib.h, ... taaj.h)
  programs/   C and C++ programs built against the library (chello.c, cmem.c, clib.c, ...)
```

### Why this way

From entry 036's design table:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Language of the library | Rust, exported under C names | C: every protocol (file service, registry, arguments) implemented twice |
| Kind of library | Static (`libc.a`), linked into each program | Shared: there is no dynamic loader |
| Headers | TheTaaJ's own, plus the compiler's (`-nostdlibinc`) | The host's: they describe Linux |
| Where it lives | A new top-level `libc/` | Inside `user/`: two build systems in one directory |
| `printf` and the like | C, in the same library | Rust: stable Rust cannot define a function that takes `...` |

### See it work

- On the host: `make libc64` builds `build/c/libc.a`. `make libc-test` runs the library's host tests (a few minutes): the Rust files that need no system (`string.rs`, `errno.rs`, `number.rs`, `words.rs`, `sh.rs`) are compiled alone with `rustc --test`, and the C files are compiled for Linux and compared with glibc.
- Read the top of `libc/src/lib.rs`: two tables, one per half, one line per file (entry 191).

### Read more

- [036 The first C program: what has to exist before main](../docs/journal/036-the-first-c-program.md)
- [191 libc's overview brought up to date](../docs/journal/191-libc-overview.md)

---

## Before `main`: crt0 and the start of a program

### The idea

The kernel does not call `main`. When the kernel starts a program it jumps to the address the ELF file names as its **entry point**, traditionally a symbol called `_start`. What the program finds there depends on the kernel: on Linux, the stack holds `argc`, the `argv` pointers and the environment; on TheTaaJ, two numbers arrive in the first two argument registers.

The code between "where the kernel starts you" and `main` is called **crt0** ("C runtime, part zero"). It is the first code in every C program, and most C programmers never see it. Its jobs:

1. set up whatever the library needs before any C runs (thread pointer, `errno`, memory);
2. build `argc` and `argv` (and the environment) in the shape C expects;
3. run **constructors**: functions marked to run before `main` (C++'s global objects, C functions with `__attribute__((constructor))`);
4. call `main`;
5. pass `main`'s return value to `exit`, which runs `atexit` handlers and flushes buffered output, then ends the process.

Since `main` is defined by the program and called by the library, the dependency runs both ways: the program calls into the library (`write`), and the library calls into the program (`main`). The linker resolves both directions in one pass. A C file with no `main` fails at link time with `undefined symbol: main`.

### An analogy

crt0 is the stage manager before a play. The actor (`main`) walks on stage expecting the set built, the lights on and the props in place. Somebody did all that before the curtain went up, and somebody clears the stage after the bow (`exit`). The analogy is imperfect in one way: crt0 also *translates*. The theatre (kernel) hands over the script in a different language from the one the actor reads.

### How TheTaaJ does it

The kernel enters a program as if calling a function with two arguments: the number of **startup handles** the program was given, and the parent's **startup flags** (chapter 06). On x86_64 those arrive in `rdi` and `rsi`; on AArch64 in `x0` and `x1`. So almost all of TheTaaJ's crt0 is an ordinary Rust function with the C calling convention, `__taaj_c_start`. `_start` itself is a few instructions of assembly before it. They keep the stack pointer the kernel started the program with as a third argument, mark the end of the call stack for debuggers (a zero frame pointer), align the stack and call the function. This is x86_64's; AArch64 and RISC-V have their own:

`libc/src/lib.rs:247-261`
```rust
#[cfg(target_arch = "x86_64")]
core::arch::global_asm!(
    ".globl _start",
    ".type _start, @function",
    "_start:",
    ".cfi_startproc",
    ".cfi_undefined rip",
    "mov rdx, rsp",
    "xor ebp, ebp",
    "and rsp, -16",
    "call __taaj_c_start",
    "ud2",
    ".cfi_endproc",
    ".size _start, . - _start",
);
```

`__taaj_c_start` finds where its stack ends from that pointer. The kernel puts nothing above it but a small gap and, after an exec, two words: the signal mask and the ignored signals of the program before. (Until sigmask-thread-1, the end was found by rounding up the address of one of the function's own locals, believing its frame to be a few hundred bytes. It was more than 16 KiB, so the end was pages low, and after an exec the mask was read from the frame's own bytes.)

`libc/src/lib.rs:334-384`
```rust
pub extern "C" fn __taaj_c_start(startup_handles: u64, argument: u64, entry_stack: usize) -> ! {
    // Where the stack ends (K25): no longer abi::stack::TOP, but a
    // random page below it - just above the gap, and after an exec the
    // two words (see `_start`).
    let above = entry_stack + ENTRY_GAP;
    let exec = argument & abi::startup::EXEC != 0;
    let top = if exec { above + abi::startup::EXEC_WORDS as usize } else { above };
    threads::stack_top(top);
    // First: the main thread's record and thread pointer, which errno
    // and the locks need (threads.rs).
    threads::init();
    taaj::set_startup(startup_handles, argument);
    // Then the stack protector's guard (stack.rs, K26), before any of
    // C's functions - the program's or libc's own - is running.
    stack::init();
    // Started by an exec (J57): the program before's signal mask and
    // ignored signals, which the kernel left at the top of this stack
    // (abi::startup::EXEC) - taken after the stack protector's guard (signal.c is C) and
    // before any of the program's code runs.
    if exec {
        let words = above as *const u64;
        // SAFETY: the kernel wrote both words there, just above the
        // entry gap; 8-aligned (the stack pointer it starts a program
        // with is 16-aligned less the gap).
        let (mask, ignored) = unsafe { (words.read_volatile(), words.add(1).read_volatile()) };
        // SAFETY: a C function of libc's (signal.c), taking two numbers.
        unsafe { __taaj_signal_inherit(mask, ignored) };
    }
    // The strings: the name it was started by, then the arguments as
    // the shell divided them - each given the zero byte that ends a C
    // string. (None can have one inside: they travelled here divided by
    // zero bytes.)
    let command_line = taaj::command_line();
    let mut strings: Vec<Vec<u8>> = Vec::new();
    strings.push(command_line.name.map_or_else(|| NAME.to_vec(), String::into_bytes));
    strings.extend(command_line.arguments.into_iter().map(|argument| argument.into_bytes()));
    for string in &mut strings {
        string.push(0);
    }
    // And its file, kept for as long as the program runs.
    if let Some(file) = command_line.file {
        let mut file = file.into_bytes();
        file.push(0);
        EXECUTABLE.store(Vec::leak(file).as_mut_ptr().cast(), core::sync::atomic::Ordering::Relaxed);
    }
    // And the array: a pointer to each, then null.
    let mut argv: Vec<*mut c_char> = strings.iter_mut().map(|string| string.as_mut_ptr().cast()).collect();
    // `strings` lives as long as the program (`exit` below never returns),
    // so its first is a name getprogname can hand out.
    PROGRAM_NAME.store(argv[0], core::sync::atomic::Ordering::Relaxed);
    argv.push(core::ptr::null_mut());
```

and, after the environment is turned into `environ`:

`libc/src/lib.rs:403-412`
```rust
    // SAFETY: a C function taking and returning nothing; what it calls
    // is the program's own code, compiled to be called exactly here.
    unsafe { __taaj_run_constructors() };
    // SAFETY: `main` is the C program's, with the signature C gives it.
    // `argv` holds `strings.len()` pointers to zero-ended strings and a
    // null, all of which live until the process ends: `exit` below
    // never returns, so neither vector is ever dropped.
    let code = unsafe { main(strings.len() as c_int, argv.as_mut_ptr()) };
    exit(code)
}
```

Rust notes for this code:

- The return type `-> !` ("never") means the function never returns. `exit` also returns `!`.
- `Vec<Vec<u8>>` is a growable list of byte strings, owned by `_start`. Normally Rust frees (drops) a `Vec` when its owner's scope ends. Here the scope never ends, because `exit` never returns, so the strings stay valid for the whole life of the program. The `// SAFETY:` comment states exactly that argument.
- `Vec::leak` gives up ownership on purpose and returns a reference that lives for ever. It is used for the program's own file name, which must outlive everything.
- `unsafe { ... }` marks code whose correctness the compiler cannot check, here calling a function defined in another language. Each `unsafe` block in this library carries a `// SAFETY:` comment saying why it is correct (`make unsafe-check` checks that they do).

The translation `_start` performs is between two ideas of "a program's arguments":

| | TheTaaJ | C |
|---|---|---|
| Arrive as | One message on a channel, each argument followed by a zero byte | An array of pointers |
| A string is | Bytes with a known length | Bytes up to the first zero |
| How many | However many are in the message | `argc`, and a null pointer after the last |
| The program's name | Sent by whoever started it (init's request) | `argv[0]` |

`main` itself is declared in Rust and defined in C, in an `extern "C"` block. Such a block is a *declaration*: "a function with this name and shape exists somewhere; the linker will find it". The same block declares the C half's functions that `_start` and `exit` call:

`libc/src/lib.rs:142-161`
```rust
extern "C" {
    /// The C program's own `main`. Declared here, defined there: the
    /// linker joins the two.
    fn main(argc: c_int, argv: *mut *mut c_char) -> c_int;

    /// The environment (libc/c/unix.c): `NAME=value` strings, then null.
    static mut environ: *mut *mut c_char;

    /// Writes out what every stream still holds (libc/c/stdio.c).
    fn __taaj_flush_streams();

    /// Calls the constructors: C++'s objects outside functions, and C
    /// functions marked `constructor` (libc/c/atexit.c).
    fn __taaj_run_constructors();

    /// Calls what atexit and __cxa_atexit registered, newest first -
    /// C++'s destructors among them - then the `destructor` functions
    /// (libc/c/atexit.c).
    fn __taaj_run_destructors();
}
```

At the other end, `exit` and `_exit` differ in one thing: whether buffered output is written out.

`libc/src/lib.rs:421-439`
```rust
#[no_mangle]
pub extern "C" fn exit(code: c_int) -> ! {
    // SAFETY: C functions taking and returning nothing. The first calls
    // the program's own handlers; the second touches only the library's
    // streams.
    unsafe {
        __taaj_run_destructors();
        __taaj_flush_streams();
    }
    taaj::exit(i64::from(code))
}

/// `_exit(code)`: ends the program at once - nothing is flushed, so
/// text still in a buffer is lost. For when the program's own state
/// can no longer be trusted.
#[no_mangle]
pub extern "C" fn _exit(code: c_int) -> ! {
    taaj::exit(i64::from(code))
}
```

The startup sequence as a picture:

```
 kernel: jump to _start(handles, flags)
   |
   v
 _start (Rust, libc/src/lib.rs)
   1. stack top, thread record + thread pointer (errno, locks need it)
   2. taaj::set_startup: remember which handles came (stdout, args, ...)
   3. stack::init: random stack-protector guard
   4. arguments message -> strings + argv[] (+ NULL)
   5. environment message -> environ[]
   6. __taaj_run_constructors()          (libc/c/atexit.c)
   7. code = main(argc, argv)            (the program)
   8. exit(code): destructors, atexit, flush streams, taaj::exit
```

**Compiling and linking.** The compiler on the host has never heard of TheTaaJ, so the Makefile tells clang to build for "no operating system" and to use TheTaaJ's headers:

`Makefile:421-424`
```make
TAAJ_CFLAGS  = --target=x86_64-unknown-none-elf -std=c11 -O2 -Wall -Wextra -Werror -ffreestanding \
               $(TAAJ_STACK_FLAGS) -fno-pic -mno-red-zone \
               -nostdlibinc -isystem $(LIBC_DIR)/include
TAAJ_LDFLAGS = -static -nostdlib --gc-sections -s -T user/user.ld
```

- `--target=x86_64-unknown-none-elf`: 64-bit x86 machine code in ELF format, for no known OS.
- `-ffreestanding`: do not assume a hosted C library (so clang will not, for instance, replace a `printf("x\n")` with `puts`).
- `-nostdlibinc -isystem libc/include`: do not look in `/usr/include` (Linux's headers), but keep the compiler's own (`stddef.h`, `stdarg.h`), which describe the machine, not the OS.
- `-mno-red-zone`: do not use the 128 bytes below the stack pointer without moving it (an x86-64 convention a signal handler would overwrite).
- `TAAJ_STACK_FLAGS`: the stack protector and stack probes (a later section).
- The linker uses `user/user.ld`, **the same linker script as the Rust programs**, so a C program is laid out exactly as the kernel's loader expects (separate segments for code, constants and data; nothing both writable and executable). `--gc-sections` drops every function nothing reaches, which is why a program carrying "the whole library" stays small.

History: until entry 069 the C flags also had `-mgeneral-regs-only`, because the kernel did not save floating-point registers between threads. `double` arithmetic was compiled into calls to integer-only helper functions ("soft float", `__divdf3` and friends). Since 069 the kernel saves each thread's floating-point state and the flag is gone (the Makefile comment above `TAAJ_CFLAGS` says so). The library's Rust half stayed soft float until hardfloat-1 (it was built for `x86_64-unknown-none`). It never passed a float across to C: strtod's helpers return the number's bits as an integer, and its maths functions are hidden (`LIBC_RUST_PRIVATE`). Since hardfloat-1 both halves are hard float, built for `targets/x86_64-unknown-none-hardfloat.json` and `aarch64-unknown-none` (chapter 13). `chello.c`'s comment about soft float is a record of that time.

**A complete program.** `chello.c` is the first C program the system ran, and it is still on every test disk. It uses no `printf`, because there was none yet:

`libc/programs/chello.c:1-92`
```c
/* chello - the first C program for TheTaaJ.
 *
 * It was compiled on another machine, by a compiler that has never
 * heard of this system, and copied to the disk as a file. It shows the
 * three things a C program is given before it has done anything: its
 * arguments, somewhere to write, and a way to end.
 *
 *   chello [WORD...]     says hello, and what it was given
 *   chello fail          the same, and exits with code 3
 *   chello exit          the same, by calling exit(4)
 *   chello float         the same, and a sum with a fraction in it
 *   chello err           the same, and a line on standard error
 *
 * There is no printf yet, so it writes its numbers itself. */

#include <stdlib.h>
#include <unistd.h>

static size_t length(const char *text)
{
    size_t n = 0;
    while (text[n] != '\0')
        n++;
    return n;
}

static void print(const char *text)
{
    write(STDOUT_FILENO, text, length(text));
}

static void print_number(int value)
{
    char digits[12];
    int at = sizeof digits;
    do {
        digits[--at] = (char)('0' + value % 10);
        value /= 10;
    } while (value > 0);
    write(STDOUT_FILENO, digits + at, sizeof digits - (size_t)at);
}

static int same(const char *a, const char *b)
{
    while (*a != '\0' && *a == *b) {
        a++;
        b++;
    }
    return *a == *b;
}

int main(int argc, char **argv)
{
    print("Hello from C\n");
    print("argc ");
    print_number(argc);
    print("\n");
    for (int n = 1; n < argc; n++) {
        print("argv[");
        print_number(n);
        print("] ");
        print(argv[n]);
        print("\n");
    }
    /* The array ends in a null pointer: C promises it. */
    if (argv[argc] != NULL)
        print("argv does not end in NULL\n");
    if (argc > 1 && same(argv[1], "err")) {
        /* Descriptor 2: not part of the output. With `chello err > f`
         * this line is on the screen, and not in f. */
        const char *complaint = "chello: this line is on standard error\n";
        write(STDERR_FILENO, complaint, length(complaint));
    }
    if (argc > 1 && same(argv[1], "float")) {
        /* The kernel does not save the floating-point registers when it
         * switches programs, so this is compiled to use none: the
         * division and the multiplication are calls to functions that
         * do them with whole numbers (soft float). `volatile` keeps the
         * compiler from working the answer out itself. */
        volatile double seven = 7.0;
        volatile int two = 2;
        double result = seven / two * 4;
        print("7.0 / 2 * 4 = ");
        print_number((int)result);
        print("\n");
    }
    if (argc > 1 && same(argv[1], "fail"))
        return 3;
    if (argc > 1 && same(argv[1], "exit"))
        exit(4);
    return 0;
}
```

### Why this way

From entry 036:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| crt0 | A Rust `_start` in the library | Assembly: nothing here needs it; the kernel enters with an ordinary call's registers |
| Linker script | The Rust programs' own (`user/user.ld`) | A second one: two layouts to keep legal for the loader |
| Floating point (in 036) | In software (`-mgeneral-regs-only`) | The FPU's registers: wrong whenever the kernel switched threads, until it saved them (it does since entry 069) |
| Warnings | `-Wall -Wextra -Werror` | Warnings that scroll past |

The `exit`/`_exit` split is from entry 041: `_exit` "flushes nothing. That is its purpose: for ending a program whose state can no longer be trusted."

### See it work

On TheTaaJ (the boot test `boot64-test` types these; `make run64` lets you type them):

| Type | You should see |
|---|---|
| `chello` | `Hello from C`, `argc 1` |
| `chello one "two words"` | `argc 3`, `argv[1] one`, `argv[2] two words` |
| `chello fail` | `chello exited with code 3` |
| `chello exit` | `chello exited with code 4` |
| `chello float` | `7.0 / 2 * 4 = 14` |
| `chello x \| wc` | `3 lines, 7 words, 30 bytes` |

On the host, `make cprogs64` builds `libc.a` and every program in `C_PROGRAMS`; `make cput C=mine` builds `libc/programs/mine.c` and puts it on `build/taaj-disk.img`.

### Read more

- [036 The first C program: what has to exist before main](../docs/journal/036-the-first-c-program.md)
- [069 A C compiler on TheTaaJ](../docs/journal/069-tcc.md) (the kernel saves floating-point state; covered in chapter 13)

---

## Standard error: a second way out

### The idea

A program says two kinds of thing: what it was asked to produce (a listing, a count), and things about itself (a file is missing, a usage line, a crash). When everything goes to the screen nobody can tell them apart. The moment output can be sent somewhere else (a file, another program), the two have different readers: the data belongs in the file, the complaint belongs on the screen of the person typing.

Unix's answer from the 1970s is to give every program **two** outputs: descriptor 1, **standard output**, and descriptor 2, **standard error**, and to let whoever starts the program point them at different places. Nothing in the kernel knows which is which. "Standard error" is a convention between a parent and a child about one more open file.

### An analogy

A shop has a counter where it hands out what customers bought, and a separate complaints desk. If the shop put complaint letters into the customers' shopping bags, the customer would take them home with the groceries. Two outlets, each with its own reader. Where it stops being accurate: a shop's complaints desk can be moved; on TheTaaJ, standard error is the screen unless a `2>` moves it (in `sh` first, at the keyboard since j82-shell-1).

### How TheTaaJ does it

A program on TheTaaJ receives its streams as **startup handles**, with a bit in the startup flags for each one it got (chapter 06). Entry 037 added one constant, `STDERR`, bit 5. The shell offers standard error as a copy of its own handle on the display, whatever the line typed did with standard output. In the C library, descriptor 2 is just an entry in the descriptor table whose `write` goes to the runtime's `write_error`:

`libc/src/descriptors.rs:610-612`
```rust
    match open {
        Open::Output => taaj::write(bytes).map_or_else(|_| fail(EIO), |_| count as isize),
        Open::Error => taaj::write_error(bytes).map_or_else(|_| fail(EIO), |_| count as isize),
```

`Open` is a Rust `enum` (a type that is one of several named variants), and `match` picks the branch for the variant at hand. `map_or_else(on_error, on_success)` turns the runtime's `Result` into the C return value: the byte count, or -1 with `errno` set.

The C library got standard error "for free" because the runtime got it. Most of entry 037's work was elsewhere: reading every program (`ls`, `cat`, `wc`, `cp` ...) and deciding, line by line, which output was data and which was a complaint.

### Why this way

From entry 037:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What standard error is | A second channel handed down at start, found by a startup flag | A message type on the output channel: every reader of every stream would have to filter |
| Where it points | Always the screen | Redirecting it (`2>`): shell syntax, a separate piece of work |
| When there is none | The words go to the kernel's debug log only | Falling back to standard output: exactly the bug being fixed |
| Rights on the handle | Send only | The shell's full rights on the display |
| The C side | `write(2, ...)` goes to `taaj::write_error` | A separate C implementation |

### See it work

On TheTaaJ (`boot64-test` checks these):

| Type | You should see |
|---|---|
| `chello err > cerr` | Only `chello: this line is on standard error` on the screen |
| `cat cerr` | `Hello from C`, `argc 2`, `argv[1] err`, and not the fourth line |
| `cat nofile \| wc` | The complaint on the screen, then `0 lines, 0 words, 0 bytes` |

### Read more

- [037 Standard error: a second way out](../docs/journal/037-standard-error.md)

---

## Memory: `malloc` and `free`

### The idea

A program often needs memory whose size it only learns while running: a line of unknown length, a list that grows. C's answer is the **heap**, managed by four functions:

- `malloc(n)`: give me `n` bytes;
- `free(p)`: I am done with the block at `p`;
- `calloc(count, size)`: `count * size` bytes, all zero, with the multiplication checked;
- `realloc(p, n)`: make the block at `p` hold `n` bytes, moving it if needed.

The hard part is one asymmetry. `free(p)` is told only the address. It is not told how big the block was. So the allocator must remember each block's size itself. The classic answer is a **header**: a few bytes just in front of the block, holding its size.

Two more ideas are needed for a fast allocator:

- **Size classes.** Rounding every request up to one of a fixed set of sizes (16, 32, 48, ...) means blocks of one class are interchangeable. Each class can keep a simple list of free blocks, so `malloc` and `free` are one step each instead of a search through all free memory.
- **Per-thread caches.** If every thread takes one global lock for each `malloc` and `free`, threads queue behind each other. A small private list of free blocks per thread lets most calls take no lock at all.

And one idea about safety: the two classic allocator bugs are **double free** (freeing a block twice, which corrupts the free lists) and **overrun** (writing past the end of a block, into the next one's header). Neither is detected by a plain allocator: the program just misbehaves later, far from the bug.

### An analogy

A coat check. You hand over a coat and get a ticket (the pointer). The attendant must know, from the ticket alone, which hook it was and how big the coat was; so the ticket has the information written on its back (the header). A cloakroom with racks of identical hook sizes (size classes) finds a free hook at once; one where every coat is placed by searching the whole room for a gap is slow. Each attendant keeping a few free hooks at their own station (per-thread cache) avoids everyone queueing at one rack. The analogy fails on double free: a real attendant would notice a second claim on the same ticket, while a plain allocator does not, unless it is built to look.

### How TheTaaJ does it

**The header.** The heap itself already existed: every Rust program on TheTaaJ has one (the `heap` crate, behind Rust's global allocator). Rust's allocator is told the size when memory comes back (`dealloc(pointer, layout)`), because a Rust type always knows its size. C's `free` is not. So `memory.rs` puts a 16-byte header in front of every block:

`libc/src/memory.rs:16-24`
```rust
//!     what the heap handed over
//!     |
//!     v
//!     +----------------+--------------------------------+
//!     | size (8) + pad |  the bytes the program asked for |
//!     +----------------+--------------------------------+
//!                      ^
//!                      |
//!                      what malloc returns, and free is given
```

Why 16 bytes when the size needs 8? Alignment. C promises that `malloc` returns memory suitable for any ordinary type, and on x86-64 the strictest (`long double`) wants 16. If blocks start on a multiple of 16 and the header were 8 bytes, the program's part would start at 16n + 8. Today the second word of the header holds the block's alignment (16 for `malloc`, more for `aligned_alloc`), with its lowest bit meaning "this block has a guard":

`libc/src/memory.rs:210-225`
```rust
/// The bytes in front of every block of malloc's, where its size and
/// alignment are kept.
const HEADER: usize = 16;
/// Every block starts on a multiple of this. C promises that what
/// malloc returns is aligned for any ordinary type; on x86-64 the
/// strictest of them (long double) wants 16. The header is the same
/// size, so the address after it is as well aligned as the block.
const ALIGNMENT: usize = pieces::ALIGNMENT;
/// The alignment word's low bit: the block has a guard after it
/// (TAAJ_MALLOC_CHECK=1). Alignments are 16 or more, so it is free.
const GUARDED: usize = 1;
/// The guard's size, and the value it holds: this, mixed with the
/// block's address, so that a guard copied from one block to another
/// is not taken for its own.
const GUARD: usize = 8;
const GUARD_VALUE: u64 = 0x6a09_e667_f3bc_c908;
```

**Size classes and pieces** (entry 208). Blocks of 8 KiB or less, header included, never reach the general heap (a first-fit free list, O(n) per call). They come from **pieces**: 64 KiB chunks, each cut into blocks of one class. The classes are 16 to 1024 in steps of 16, then four steps between each power of two up to 8192:

`heap/src/pieces.rs:56-69`
```rust
/// The class for a block of `whole` bytes (malloc's header included), or
/// None if it is bigger than the largest.
pub fn class_of(whole: usize) -> Option<usize> {
    if whole <= SMALL_MAX {
        return Some(whole.div_ceil(ALIGNMENT).max(1));
    }
    if whole > LARGEST {
        return None;
    }
    // The power of two just below, and which quarter above it.
    let power = 1usize << (usize::BITS - 1 - (whole - 1).leading_zeros());
    let quarter = (whole - power).div_ceil(power / 4);
    Some(SMALL_MAX / ALIGNMENT + 4 * (power.trailing_zeros() as usize - 10) + quarter)
}
```

Above 1 KiB a block is therefore at most a quarter bigger than asked. Pieces are aligned on 64 KiB, so **the piece a block belongs to is its address with the low 16 bits cleared**: nothing has to be looked up when a block is freed. `Option<usize>` is Rust's "maybe a number": `Some(n)` or `None`.

```
 a piece (64 KiB, on a 64 KiB boundary), class 48 bytes
 +---------+------+------+------+------+------+-- ... --+
 | Piece   | blk  | blk  | blk  | blk  | blk  |  uncut  |
 | header  | 48 B | 48 B | 48 B | 48 B | 48 B |  room   |
 +---------+------+------+------+------+------+-- ... --+
 ^ block address & !(64 KiB - 1)
   free blocks are chained: each free block's first word = next free block
```

**The per-thread cache.** Each thread's record (in `threads.rs`) holds a `Cache`: a short list of free blocks per class, 16 KiB's worth, at least 4 and at most 64 blocks. `malloc` pops from it with no lock; only when it is empty does it take the lock over the pieces and fetch half a list at once. `free` pushes to it; only when it is full does it give half back:

`libc/src/memory.rs:271-301`
```rust
/// A block of `class`: from this thread's cache, or a batch from the
/// pieces into it.
fn take_small(class: usize) -> *mut u8 {
    let cache = crate::threads::malloc_cache();
    // SAFETY: this thread's own cache: nothing else uses it while this
    // runs.
    unsafe {
        let block = (*cache).pop(class);
        if !block.is_null() {
            return block;
        }
        with_pieces(|pieces| (*cache).refill(pieces, class, new_piece))
    }
}

/// Gives a block of `class` back: to this thread's cache, and half of
/// that to the pieces if it is full.
///
/// # Safety
/// `block` is a block of `class` that take_small gave, not in use.
unsafe fn give_small(block: *mut u8, class: usize) {
    let cache = crate::threads::malloc_cache();
    // SAFETY: this thread's own cache; the caller's promise for the
    // block.
    unsafe {
        if !(*cache).push(class, block) {
            with_pieces(|pieces| (*cache).drain(pieces, class, pieces::cache_limit(class) / 2, release_piece));
            (*cache).push(class, block);
        }
    }
}
```

`with_pieces(|pieces| ...)` takes a **closure** (an anonymous function, written `|arguments| body`): it locks, runs the closure with exclusive access to the pieces, and unlocks. This "pass the work into the function that holds the lock" pattern makes it impossible to forget the unlock.

**Mistakes caught.** `free` reads the header before believing it. A freed block has a mark (`FREED`, a value no live block's alignment word can be) in its second word. A header that makes no sense means the pointer never came from `malloc`:

`libc/src/memory.rs:385-399`
```rust
unsafe fn header(pointer: *mut c_void) -> Header {
    // SAFETY: the caller's promise; malloc wrote both words, aligned.
    let (size, word) = unsafe {
        let at = pointer.cast::<u8>().sub(HEADER).cast::<usize>();
        (at.read(), at.add(1).read())
    };
    if word == pieces::FREED {
        mistake("free or realloc of a block already freed", pointer);
    }
    let alignment = word & !GUARDED;
    if !alignment.is_power_of_two() || !(ALIGNMENT..=ALIGNMENT_MAX).contains(&alignment) || size > isize::MAX as usize {
        mistake("free or realloc of an address malloc never returned", pointer);
    }
    Header { size, alignment, guarded: word & GUARDED != 0 }
}
```

`mistake` writes the message to standard error and calls `abort`, so the program ends with SIGABRT before the lists are spoiled. This costs one comparison, so it is always on. With `TAAJ_MALLOC_CHECK=1` in the environment, every block also gets an 8-byte guard after it, checked at `free` ("something wrote past the end of a block"), new blocks are filled with `0xaa` and freed ones with `0xdd`. The environment variable is noticed by `_start` (`memory::note_environment`), not by calling `getenv`: calling `getenv` from `malloc` pulled all of `unix.c` into every program and made each one 66 KiB bigger (entry 208's "What it costs a program").

**`calloc`** exists separately from `malloc` because of one multiplication:

`libc/src/memory.rs:565-579`
```rust
#[no_mangle]
pub extern "C" fn calloc(count: usize, size: usize) -> *mut c_void {
    // The multiplication is the reason calloc exists as well as malloc:
    // done by hand, `malloc(count * size)` can wrap round to a small
    // number, and the program then writes far past a small block.
    let Some(total) = count.checked_mul(size) else {
        return no_memory();
    };
    let block = malloc(total);
    if !block.is_null() {
        // SAFETY: malloc returned `total` writable bytes.
        unsafe { ptr::write_bytes(block.cast::<u8>(), 0, total) };
    }
    block
}
```

`checked_mul` returns `None` instead of wrapping around on overflow; `let Some(x) = ... else { ... }` ("let-else") runs the `else` block when the pattern does not match.

**`realloc`** keeps a block where it is when the new size is still in the same class (a string grown a little at a time mostly is); otherwise it takes a new block, copies, and frees the old one. `malloc(0)` returns a real, freeable, non-null address. Out of memory, every function returns null with `errno` set to `ENOMEM`: unlike Rust's `Vec`, which panics, C's contract is that the program is told and decides.

### Why this way

From entries 038 and 208:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The heap under `malloc` | The runtime's existing heap | A second heap for C: two allocators in one process, twice the bugs |
| Where a block's size is kept | A 16-byte header in front of the block | A table of address to size (a search on every `free`); changing the `heap` crate to remember sizes (every Rust allocation would pay, and Rust already knows its sizes) |
| Header size | 16 bytes | 8: the program's address would be 8 off a multiple of 16 |
| `malloc(0)` | A real, freeable, non-null address | `NULL`: then `NULL` means both "no memory" and "you asked for nothing" |
| Out of memory | `NULL` | Panicking as `Vec` does: not C's contract |
| Small blocks (208) | Classes to 8 KiB in 64 KiB pieces, a lock-free cache per thread | One lock for every call: on four threads each call took about ten times as long as on one |
| Double free (208) | A `FREED` mark checked at every `free`: always on, one comparison | Nothing: the lists are corrupted and the program fails somewhere else |
| Overruns (208) | A guard checked at `free`, only with `TAAJ_MALLOC_CHECK=1` | Always: costs 8 bytes a block and a fill (entry 208 measured 796 ms against 670 ms with checking) |

What is still not done (entry 208): blocks over 8 KiB still go to the O(n) heap under one lock; a double free is caught only if the block has not been handed out again in between; an overrun is caught at `free`, not when it happens.

### See it work

- On the host: `cargo test` in `heap/` runs the pieces' tests (23 tests in the crate, among them `classes_fit_and_waste_at_most_a_quarter`, `the_cache_fills_by_half_and_drains_back`, `caches_of_two_threads_share_the_pieces`). It takes under a second.
- On TheTaaJ (`boot64-test` and `aarch64-keys-test` type the first ones):

| Type | You should see |
|---|---|
| `cmem` | `strings: 28 checks, all passed`, `memory: 23 checks, all passed` |
| `cmem sort pear apple fig apple` | `apple apple fig pear` |
| `cmem huge` | `cmem: no memory for a terabyte`, exit code 1 |
| `cmem twice` | `malloc: free or realloc of a block already freed (the block at 0x...)`, then `cmem was ended by signal 6 (SIGABRT)` |
| `with programs sh -c "TAAJ_MALLOC_CHECK=1 cmem past"` | `malloc: something wrote past the end of a block (...)`, and SIGABRT |
| `cmem bench 4` | `bench: 4 threads, 8000000 rounds, ...`: about 230 ms under KVM (entry 208) |

The two mistake modes of `cmem.c` are deliberately small:

`libc/programs/cmem.c:391-407`
```c
    if (argc > 1 && strcmp(argv[1], "twice") == 0) {
        char *block = malloc(40);
        free(block);
        free(block);
        print("cmem: freed twice, and nobody saw\n");
        return 0;
    }
    if (argc > 1 && strcmp(argv[1], "past") == 0) {
        char *block = malloc(40);
        /* Through a volatile pointer: the compiler may not see the bug
         * and remove it. */
        char *volatile at = block + 40;
        *at = 'x';
        free(block);
        print("cmem: wrote past a block, and nobody saw\n");
        return 0;
    }
```

### Read more

- [038 Memory and strings: malloc, free, and the sixteen bytes in front](../docs/journal/038-memory-and-strings.md)
- [208 A faster malloc: size classes, a cache per thread, and mistakes caught](../docs/journal/208-malloc.md)

---

## Strings and `errno`

### The idea

A **C string** is not a type. It is a promise: "at this address there are bytes, and somewhere after them one that is zero". Every function in `string.h` finds the length by walking to that zero. If the zero is missing, the function reads (or writes) past the end. That is why C's string functions are behind so many security holes.

**`errno`** is how a C function says why it failed. A function has one return value, usually spoken for (`read` returns a byte count). So failure is a value that cannot be an answer (usually -1, or `NULL`), and the reason is left in a variable everybody agrees on, `errno`, to be read straight after the failed call. Nothing resets it on success. With threads, each thread needs its own `errno`; glibc and musl make `errno` a macro, `(*__errno_location())`, that finds the running thread's copy.

### An analogy

A C string is a train whose length you learn only by walking along it until you reach the guard's van. If the van has been uncoupled, you walk off the end of the platform. `errno` is the slip of paper a shop clerk leaves on the counter after saying "no": the "no" is the return value, the slip says why, and the next customer's transaction may replace it.

### How TheTaaJ does it

`string.rs` keeps the `unsafe` part small: it turns the C string into a Rust **slice** (a pointer plus a length) once, at the top, and does the real work in safe Rust:

`libc/src/string.rs:56-64`
```rust
/// A C string as a Rust slice: its bytes, without the zero.
///
/// # Safety
/// `s` must point to a string that ends in a zero byte, which is not
/// changed while the slice is in use.
unsafe fn bytes<'a>(s: *const c_char) -> &'a [u8] {
    // SAFETY: `length` bytes are readable: it has just walked them.
    unsafe { slice::from_raw_parts(s.cast::<u8>(), length(s)) }
}
```

`'a` is a **lifetime parameter**: it names how long the returned borrow is valid. Here the compiler cannot know, so the caller's safety promise covers it. With that, `strcmp` is one comparison, because comparing two byte slices in Rust is already dictionary order with bytes as numbers 0 to 255, which is exactly C's rule:

`libc/src/string.rs:82-92`
```rust
#[cfg_attr(not(test), no_mangle)]
pub unsafe extern "C" fn strcmp(a: *const c_char, b: *const c_char) -> c_int {
    // SAFETY: the caller's promise. Comparing the slices is comparing
    // the strings: a string that is the start of another is the lesser
    // in both, since the zero that ends it is less than any byte.
    match unsafe { bytes(a).cmp(bytes(b)) } {
        Ordering::Less => -1,
        Ordering::Equal => 0,
        Ordering::Greater => 1,
    }
}
```

`#[cfg_attr(not(test), no_mangle)]` means "apply `no_mangle`, except when compiling tests". The host test (`rustc --test libc/src/string.rs`) links with the host's glibc, and Rust's own standard library calls `strcmp` internally. With `no_mangle` the test program's own `strcmp` would quietly replace glibc's, and the test would be testing itself. Without it in test builds, the functions keep mangled names and collide with nothing.

The functions told a limit (`strncmp`, `strncpy`, `strnlen`) do not use `bytes`, because their caller has only promised `n` readable bytes and there may be no zero at all. They use `length_within(s, max)`, which never looks past `max`.

Five functions are not written here at all: `memcpy`, `memmove`, `memset`, `memcmp` and `strlen` come with `compiler_builtins`, Rust's support library, which is inside `libc.a`. The Rust compiler itself emits calls to them (a large struct copy becomes `memcpy`), so on a target with no OS it brings its own.

**`errno`** began (entry 040) as one `AtomicI32` called `errno`. With real threads it became a field of each thread's record, reached through `__errno_location()`. The Rust code still writes `errno.store(...)`:

`libc/src/errno.rs:22-54`
```rust
/// errno itself. Each thread has its own (threads.rs keeps it in the
/// thread's record), and C reaches it through `__errno_location()`, as
/// errno.h's `#define errno (*__errno_location())` says. Rust code here
/// says `errno.store(code, ...)` and `errno.load(...)`, as when errno
/// was one atomic int: the two methods find the running thread's.
#[allow(non_upper_case_globals)]
pub static errno: Errno = Errno;

pub struct Errno;

#[cfg(not(test))]
extern "C" {
    fn __errno_location() -> *mut c_int;
}

/// Compiled alone, on the host, there are no threads: one errno.
#[cfg(test)]
unsafe fn __errno_location() -> *mut c_int {
    static mut ERRNO: c_int = 0;
    &raw mut ERRNO
}

impl Errno {
    pub fn store(&self, code: c_int, _order: Ordering) {
        // SAFETY: the running thread's errno, which only it touches.
        unsafe { *__errno_location() = code };
    }

    pub fn load(&self, _order: Ordering) -> c_int {
        // SAFETY: as above.
        unsafe { *__errno_location() }
    }
}
```

`pub struct Errno;` is a **unit struct** (a type with no fields). Its methods keep the old call sites unchanged while the storage moved: a small example of hiding a change behind an interface. One generic helper sets `errno` and produces -1 in whatever type the C function returns:

`libc/src/descriptors.rs:349-353`
```rust
/// Leaves the reason in errno and gives the -1 that says "look there".
pub(crate) fn fail<T: From<i8>>(code: c_int) -> T {
    errno.store(code, Ordering::Relaxed);
    T::from(-1)
}
```

`T: From<i8>` means "any type that can be made from an `i8`" (`c_int`, `isize`, `i64` all can). The compiler picks `T` from the return type of the function that says `return fail(EBADF)`.

The error numbers are Linux's (a program that prints one is understood by anyone); the words are TheTaaJ's. Where the file service already had words for a thing, `strerror` uses them, so a C program's complaint reads like the shell's: `ENOENT` is "no such file or directory", `EACCES` is "this program was not given that (the files, or a port below 1024)".

### Why this way

From entries 038 and 040:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| String functions' insides | Turn the pointer into a slice, then safe Rust | Pointer loops throughout: more `unsafe`, each a place to be off by one |
| The five `mem*`/`strlen` | The ones `compiler_builtins` brings | Writing them: the compiler's own generated calls go to the same names either way |
| Host tests | `rustc --test` on the one file | A new crate (too much structure for eleven functions); testing only in the booted system (slow) |
| `errno` numbers | Linux's | TheTaaJ's own: nothing gained, every debugging habit lost |
| `errno` storage (040) | `AtomicI32` named `errno` | `static mut`: `unsafe` at every use. (Since threads, a field per thread, entry 191.) |

### See it work

- On the host: `make libc-test` includes `string-test` (`rustc --test libc/src/string.rs`) and `errno-test`.
- On TheTaaJ: `cmem` prints `strings: 28 checks, all passed`, including `strcmp("\xe9", "z") > 0` ("strcmp compares as unsigned").

### Read more

- [038 Memory and strings](../docs/journal/038-memory-and-strings.md)
- [040 File descriptors](../docs/journal/040-file-descriptors.md) (errno)
- [191 libc's overview brought up to date](../docs/journal/191-libc-overview.md) (errno per thread)

---

## `printf` and formatting

### The idea

`printf` turns a **format string** and some values into text:

```c
printf("%s has %d items, %5.2f%% done\n", name, count, ratio);
```

Each `%...` is a **conversion specification**:

```
%  [flags]  [width]  [.precision]  [length]  conversion
   - 0 + space #     5 or *        .3 or .*   hh h l ll z j t L     d i u x X o c s p f e g a %
```

`printf` is a **variadic** function: declared `int printf(const char *format, ...)`, it takes any number of arguments of any type. Nothing in the call says what the types are; only the format string does, at run time. C walks such arguments with `va_list`, `va_start`, `va_arg(list, type)` and `va_end`. `va_arg` trusts the type it is told completely: say `int` where a `long` was passed and it reads half of it. This is the most famous sharp edge in C, and also why the **length modifier** (`%ld`, `%zu`) matters: it is not about printing, it is about how many bytes to take off the argument list.

One more C rule: arguments smaller than `int` (`char`, `short`) are **promoted** to `int` when passed through `...`. So `%hhd` cannot fetch a `char`; there is none. It fetches an `int` and cuts it back.

`snprintf(buffer, size, format, ...)` is the safe variant: it never writes more than `size` bytes (the zero included) and returns how long the *whole* text would have been. `snprintf(NULL, 0, ...)` is therefore how to ask "how big a buffer do I need?".

### An analogy

A form letter with blanks: "Dear ___, your order of ___ items ...". The format string is the letter; the arguments are a stack of cards to fill the blanks, in order. The clerk filling it in cannot see what is written on a card's back; the letter says "this blank takes a number". If the letter says "number" and the card is a name, the clerk writes nonsense, and every later blank is filled from the wrong card. The analogy stops at the compiler: clang can read a literal format and check the cards before the letter is ever sent (`__attribute__((format(printf, 1, 2)))` in the header).

### How TheTaaJ does it

`printf` is the first piece of the library written in C, because stable Rust cannot *define* a function that takes `...`. It is split into two halves, and the split is the design:

```
                    format.c                          stdio.c
        +------------------------------+    +---------------------------+
        |  __taaj_format(emit, ctx,    |    |  printf  fprintf  vprintf |
        |                format, args) |<---|  vfprintf  puts  fputs    |
        |                              |    |  putchar  putc  fputc     |
        |  snprintf  vsnprintf         |    |  stdout  stderr           |
        |  sprintf   vsprintf asprintf |    +-------------+-------------+
        +------------------------------+                  | write(fd, ...)
         asks the system for nothing                      v
         -> can be tested on the host            the Rust half of libc.a
```

The formatter does not know where its text goes. It is given a function to call with each piece:

`libc/c/format.h:1-15`
```c
/* format.h - between the two halves of printf. Not for programs. */
#ifndef _TAAJ_FORMAT_H
#define _TAAJ_FORMAT_H

#include <stdarg.h>
#include <stddef.h>

/* Where formatted text goes: called with each piece, in order. */
typedef void (*emit_fn)(void *context, const char *bytes, size_t count);

/* Works through a printf format, handing the text to emit piece by
 * piece. Returns how many bytes that was. */
int __taaj_format(emit_fn emit, void *context, const char *format, va_list arguments);

#endif
```

An `emit_fn` is a **function pointer**; the `void *context` beside it is how C does what a Rust closure does: the function gets back whatever private data it needs, as an untyped pointer it casts to its own struct. `snprintf` gives the formatter a function that copies into a buffer:

`libc/c/format.c:909-939`
```c
struct buffer {
    char *to;
    size_t room; /* bytes that may be written, the zero not counted */
    size_t used;
};

static void into_buffer(void *context, const char *bytes, size_t count)
{
    struct buffer *buffer = context;
    size_t fits = buffer->room - buffer->used;
    if (count < fits)
        fits = count;
    /* With no room there may be no buffer at all: snprintf(NULL, 0, ...)
     * asks only for the length, and a null pointer is not to be added
     * to, even by nothing. */
    if (fits == 0)
        return;
    memcpy(buffer->to + buffer->used, bytes, fits);
    buffer->used += fits;
}

/* Writes at most size bytes, the zero included, and returns how long
 * the whole text is - which is how a caller learns it did not fit. */
int vsnprintf(char *to, size_t size, const char *format, va_list arguments)
{
    struct buffer buffer = { to, size > 0 ? size - 1 : 0, 0 };
    int total = __taaj_format(into_buffer, &buffer, format, arguments);
    if (size > 0)
        to[buffer.used] = '\0';
    return total;
}
```

The `if (fits == 0) return;` line is entry 039's one real bug. `memcpy(NULL + 0, ..., 0)` copies nothing and gives the right answer on every machine, but adding zero to a null pointer is undefined behaviour in C. The address and undefined-behaviour **sanitizers** (`-fsanitize=address,undefined`, extra checks compiled into the test program) stopped the host test there, though all 123 comparisons of output had passed.

Inside the formatter, integer conversions fetch by length modifier, with the promotion rule applied:

`libc/c/format.c:761-780`
```c
        case 'd':
        case 'i': {
            /* Anything smaller than an int was made an int on its way
             * here (C does that to every argument after the dots), so
             * char and short are fetched as int and cut back down. */
            intmax_t value;
            switch (length) {
            case CHAR:       value = (signed char)va_arg(arguments, int); break;
            case SHORT:      value = (short)va_arg(arguments, int); break;
            case LONG:       value = va_arg(arguments, long); break;
            case LONG_LONG:  value = va_arg(arguments, long long); break;
            case SIZE:       value = (intmax_t)va_arg(arguments, size_t); break;
            case MAX:        value = va_arg(arguments, intmax_t); break;
            case DIFFERENCE: value = va_arg(arguments, ptrdiff_t); break;
            default:         value = va_arg(arguments, int); break;
            }
            uintmax_t size = value < 0 ? 0 - (uintmax_t)value : (uintmax_t)value;
            put_number(&out, &spec, size, value < 0, 1, 10, 0);
            break;
        }
```

The last two lines handle the one number with no positive twin: `-9223372036854775808`. `-value` would overflow, which for a signed type is undefined in C. Computing the size in *unsigned* arithmetic, where wrapping is defined, makes the special case disappear. `put_number` then writes `[spaces] [sign] [0x] [zeros] digits [spaces]`, producing the digits last-first into a small buffer.

Floating point (`%f %e %g`) arrived in entry 069 and was made exact for every type in entry 209; hexadecimal `%a` in 199 (later sections). `%n`, which *writes* through a pointer taken from the arguments and is the heart of most format-string attacks, is deliberately not supported. An unknown conversion is printed as written.

**A complete program.** `cprint.c` checks what only a running program can: that the text arrives whole, in order, on each stream.

`libc/programs/cprint.c:1-59`
```c
/* cprint - printf, used from C.
 *
 *   cprint [WORD...]     prints lines with printf, and its arguments
 *   cprint long          one printf of more than its buffer holds
 *
 * What printf makes of every kind of format is checked on the host,
 * against the host's own (libc/c/format_test.c). This checks the other
 * half, which only a running program can: that the text arrives - on
 * the screen, in a file, down a pipe - whole and in order. */

#include <limits.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

int main(int argc, char **argv)
{
    if (argc > 1 && strcmp(argv[1], "long") == 0) {
        /* 600 bytes and a new line from one call: more than twice what
         * printf gathers before it writes, so it must write part-way
         * through and lose nothing. `cprint long | wc` counts them. */
        char run[601];
        memset(run, 'x', 600);
        run[600] = '\0';
        printf("%s\n", run);
        return 0;
    }

    int lines = 0;
    lines += printf("printf: %d %d %x %#X [%5s] [%-5s] [%05d] %c 100%%\n", 42, -7, 255, 42, "hi", "hi", 42, 'x') > 0;
    lines += printf("sizes: %zu %lld\n", SIZE_MAX, LLONG_MIN) > 0;

    /* What printf returns is how many bytes it wrote. */
    int count = printf("12345\n");
    lines++;
    lines += printf("printf returned %d\n", count) > 0;

    /* snprintf: never more than the buffer, and it says how long the
     * whole text would have been. */
    char small[8];
    int wanted = snprintf(small, sizeof small, "%s, %s", "hello", "world");
    lines += printf("snprintf: wanted %d, kept <%s>\n", wanted, small) > 0;

    for (int n = 1; n < argc; n++)
        lines += printf("argument %d of %d: %s\n", n, argc - 1, argv[n]) > 0;

    /* The plain ones. */
    lines += puts("puts: a line of its own") >= 0;
    fputs("fputs and ", stdout);
    putchar('p');
    putc('u', stdout);
    fputc('t', stdout);
    fputs("char\n", stdout);
    lines++;

    /* And the other stream: not part of the output. */
    fprintf(stderr, "cprint: %d lines went to standard output\n", lines);
    return 0;
}
```

### Why this way

From entry 039:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Language | C, for this part only | Rust: defining a function that takes `...` is not something stable Rust allows |
| How the library is built | cargo makes the Rust archive; clang compiles `libc/c/*.c`; `ar` adds them to a copy, `build/c/libc.a` | Linking the C objects separately on every program's line: "the C library" would not be one file |
| Shape | A formatter that calls an `emit` function; `snprintf` and `printf` on top | `printf` formatting into a big buffer with `vsnprintf`: a long `%s` would need a buffer as long as the string |
| `%n` | Not there | It writes through a pointer from the arguments: the heart of format-string attacks |
| Unknown conversion | Printed as written | Printing nothing: a mistake in a format should show |
| A null `%s` | `(null)` | Crashing, which the standard allows |
| Host test | Compare with the host's `snprintf`, sanitizers on | Hand-written expected strings: my misreadings would be in both code and test |

### See it work

- On the host: `make libc-test` prints `format: 4154 checks, all the same as the host's printf` (the count of entry 246). The test compiles `format.c` for Linux with its names renamed (`snprintf` becomes `taaj_snprintf`), runs the same format through both, and compares all 512 bytes of each buffer, so a byte written past the zero is a failure too.
- On TheTaaJ (`boot64-test`):

| Type | You should see |
|---|---|
| `cprint one "two words"` | `printf: 42 -7 ff 0X2A [   hi] [hi   ] [00042] x 100%`, `sizes: 18446744073709551615 -9223372036854775808`, `printf returned 6`, `snprintf: wanted 12, kept <hello, >`, ..., and on standard error `cprint: 9 lines went to standard output` |
| `cprint long \| wc` | `1 line, 1 word, 601 bytes` |

### Read more

- [039 printf: the first C in the C library](../docs/journal/039-printf.md)

---

## File descriptors

### The idea

A **file descriptor** is a small whole number a program holds instead of "the thing I am reading or writing". `open` returns one; `read`, `write`, `lseek` and `close` take one. Descriptors 0, 1 and 2 exist from the start: standard input, output and error.

On Unix the number is an index into a table **the kernel keeps for each process**. Each entry points to an **open file description**: a kernel object that remembers which file it is and, above all, the **offset**, where the next `read` or `write` happens. `read(fd, buf, 100)` means "the next 100 bytes", and the kernel knows what "next" means. Several descriptors can share one description (`dup` makes a second number for the same one), and then they share the offset too.

Rules worth knowing because programs rely on them:

- `open` returns the **lowest** free number. Old code does `close(0); open("file", O_RDONLY);` to replace its standard input.
- The access mode is a two-bit *number*, not flags: `O_RDONLY` is 0, `O_WRONLY` 1, `O_RDWR` 2. "Is it readable?" is `(flags & O_ACCMODE) != O_WRONLY`, never `flags & O_RDONLY` (which is always 0).
- `read` may return fewer bytes than asked (a **short read**). Zero means the end.
- `lseek` changes the offset and does no I/O at all.

### An analogy

A library reading room. You hand in a request slip and get a numbered tag (the descriptor). The librarian's ledger (the kernel's table) says, for tag 3, which book and which page you are on. Two people with tags for the same ledger line (after `dup`) share the bookmark. The analogy breaks on TheTaaJ, which has no librarian with a ledger: the next paragraphs show where the bookmark lives instead.

### How TheTaaJ does it

TheTaaJ's kernel knows nothing about files. It has channels, memory objects and processes (chapter 07). Files belong to the **file service** (chapter 10). So the descriptor table cannot live in the kernel, and it lives in the program, inside the C library:

`libc/src/descriptors.rs:10-33`
```rust
//! On Unix the kernel keeps the table those numbers index, and for an
//! open file it remembers where the program has got to. Here the kernel
//! knows nothing of files, so the table is here, in the program's own
//! memory, and an open file is
//!
//!     a channel   to the file service, for that one file (J60): the
//!                 service knows which file it is, so the requests on
//!                 it name nothing
//!     an offset   where the next read or write starts
//!     the flags   it was opened with
//!     the path    it was opened by, for the few calls that want a name
//!                 (fchdir, fdopendir)
//!
//! `read` asks for bytes from that offset on the file's channel, and
//! moves the offset on. `lseek` only changes a number. `close` closes
//! the channel when no `dup` of the descriptor is left, and the service
//! lets the file go.
//!
//! Because the channel is the file and not its name, a descriptor
//! behaves as Unix's does: rename the file while it is open, and the
//! descriptor still reads and writes it; remove it, and the descriptor
//! keeps it - the name is gone, the file is not, until it is closed.
//! And the channel can be handed to another program (spawn.rs), which
//! then has that file, whatever happens to its name.
```

History: in entry 040 the file service remembered nothing between requests, and an open file in the C library was only a path, an offset and flags. Every `read` named the whole path. That made descriptors follow the *name*: rename an open file and the descriptor read whatever now had the old name. Entry 115 (J60) changed the file service to hand out a channel per open file, which is what the code above describes. The rename and remove behaviour is now Unix's.

What a descriptor can stand for is a Rust enum. Each variant carries the data it needs:

`libc/src/descriptors.rs:74-89`
```rust
#[derive(Clone)]
pub(crate) enum Open {
    Input,
    Output,
    Error,
    /// Shared with the descriptors `dup` made of it: one offset, moved
    /// by a read through any of them - POSIX's "open file description".
    File(SharedFile),
    /// Shared with the descriptors `dup` made of it, unread bytes and
    /// all.
    Socket(Shared<crate::sockets::Socket>),
    /// One end of a stream channel: a pipe's (pipes.rs). Shared with
    /// the descriptors `dup` made of it.
    PipeRead(crate::pipes::ReadEnd),
    PipeWrite(crate::pipes::WriteEnd),
}
```

`SharedFile` is `Arc<Mutex<File>>`. `Arc` is a reference-counted pointer: cloning it makes another pointer to the same value, and the value is freed when the last pointer goes. `Mutex` lets one thread at a time change what is inside. So `dup` (which is `Clone` on the enum) gives two descriptors that point at one `File` with one offset: POSIX's open file description, in one type. The `File` itself:

`libc/src/descriptors.rs:107-117`
```rust
pub(crate) struct File {
    /// The file's own channel to the file service: closed when the last
    /// descriptor sharing this File is closed.
    pub(crate) file: taaj::files::File,
    /// From the root, with the '/' in front: the name it was opened by,
    /// whatever directory that was said in. Only for the calls that need
    /// a name - it is not kept up to date if the file is renamed.
    pub(crate) path: String,
    pub(crate) offset: u64,
    pub(crate) flags: c_int,
}
```

The table starts with 0, 1 and 2 as ordinary entries, which is why `write(1, ...)` and `write(3, ...)` are the same function and why `close(1)` works:

`libc/src/descriptors.rs:190-196`
```rust
    fn new() -> State {
        let mut table = Vec::with_capacity(OPEN_MAX);
        table.extend([Some(Open::Input), Some(Open::Output), Some(Open::Error)]);
        let mut state = State { table, cloexec: 0, files: None, net: None };
        state.inherit();
        state
    }
```

`inherit()` reads descriptors 3 and up that the parent handed down (a later section). `OPEN_MAX` is 32. The `files` field is an `Option<Option<Arc<Files>>>`: the outer `Option` says "have I asked for the file service yet?", the inner "was I given one?". A program that never opens a file never asks.

`lseek` shows best that the offset is just a number someone has to hold:

`libc/src/descriptors.rs:858-887`
```rust
pub extern "C" fn lseek(fd: c_int, offset: i64, whence: c_int) -> i64 {
    let file = match with(|state| state.entry(fd)) {
        Some(Open::File(file)) => file,
        Some(_) => return fail(ESPIPE),
        None => return fail(EBADF),
    };
    {
        let mut file = file.lock();
        let from = match whence {
            SEEK_SET => 0,
            SEEK_CUR => file.offset,
            SEEK_END => {
                match file.file.size() {
                    Ok(size) => size,
                    Err(error) => return fail(reason(error)),
                }
            }
            _ => return fail(EINVAL),
        };
        // Before the start is nowhere; and the place must fit the
        // signed number it is returned as.
        match from.checked_add_signed(offset).filter(|&place| i64::try_from(place).is_ok()) {
            Some(place) => {
                file.offset = place;
                place as i64
            }
            None => fail(EINVAL),
        }
    }
}
```

Only `SEEK_END` talks to the file service (to learn the size). `checked_add_signed` adds a signed number to an unsigned one and gives `None` below zero or on overflow.

**Who may open a file at all.** On Unix it depends on permission bits and who you are. On TheTaaJ it depends on **what the program was handed when it started** (chapter 07, capabilities): the shell gives a program the file service only when told, with `with files` (read and write) or `with readonly`. `open` just reports truthfully what it meets: `EACCES` with no file service, `EROFS` on a read-only one.

`open` itself is C in `libc/c/fcntl.c`, because its third argument (the mode) is optional and that is `...` again; it calls the Rust `__taaj_open` with the two arguments that matter. The mode is accepted and ignored: files here have no permissions.

### Why this way

From entries 040 and 092 (and 115 for the current form):

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the descriptor table lives | In the program, in the C library | In the kernel (it has no files); in the file service (it would have to remember clients and survive their crashes) |
| Descriptors 0, 1, 2 | Ordinary entries in the same table | Special cases in `read`/`write`: then `close(1)` could not work |
| Number returned by `open` | The lowest free | The next unused: C promises lowest, and old code relies on it |
| Limit | 32 open at once | No limit: a leak grows until memory runs out, far from its cause |
| No access to files | `EACCES`, at `open` | Failing at start-up: a program that never opens a file should not care |
| `open`'s third argument | C wrapper taking `...`, mode ignored | Three fixed arguments in Rust: works on this calling convention, and is a lie in the header |
| `dup` and offsets (092) | Shared (`Arc<Mutex<File>>` today; `Rc<RefCell<File>>` in 092) | A copy each: `read <&3` twice in the shell read the same line twice |

### See it work

On TheTaaJ (`boot64-test` types these):

| Type | You should see |
|---|---|
| `with files cfile check` | `files: 48 checks, all passed` |
| `cfile cat welcome` | `cfile: welcome: this program was not given that ...` (no file service) |
| `with readonly cfile write cno x` | `cno: the files are read-only here` |
| `with files cfile write cnote made by c` | `cnote: 10 bytes` |

On the host, `make libc-test` runs `errno-test`: every message is a C string with one zero, no two alike, and the numbers match Linux's.

### Read more

- [040 File descriptors: where an open file lives when nobody keeps it](../docs/journal/040-file-descriptors.md)
- [115 Open files as handles: a descriptor is the file, not its name](../docs/journal/115-file-handles.md)

---

## `FILE` streams and their buffers

### The idea

`read(fd, &byte, 1)` is expensive on any system: on Unix it is a system call per byte. On TheTaaJ it is worse: a message to the file service and its answer, two context switches, per byte. The fifty-year-old cure is a **buffer** in the program: read a big piece once and hand out bytes from memory; collect written bytes in memory and send them in one big write. That buffer, together with the descriptor behind it, is a **stream**: C's `FILE`. Everything in `stdio.h` that is not `printf` exists for this.

A buffer creates a second truth: the stream's position and the descriptor's offset differ. After `fputc`, the program has written a byte that the file has not got. After one `fgetc`, the program has read one byte while the descriptor has read a whole buffer's worth ahead. Most of a stdio implementation is keeping those two in step at every place where the difference could show: before changing direction, before `fseek`, at `ftell`, at `exit`.

And it raises a question `write` never did: **how long may text wait?** C has three answers, called buffering modes:

| Mode | Text is sent | Typical use |
|---|---|---|
| Fully buffered | when the buffer is full | files; `stdout` into a file or pipe |
| Line buffered | at each new line | `stdout` on a terminal |
| Unbuffered | at once | `stderr` |

Two classic C puzzles come straight from this: `printf` followed by `write` comes out in the other order; and `printf("no newline")` followed by a crash prints nothing.

Two more classic pitfalls: `fgetc` returns `int`, not `char`, because it has 257 answers (bytes 0 to 255, and `EOF`, which is -1). And `feof` looks backwards: it says a read *has* hit the end, not that the next will. So `while (!feof(f)) { fgets(...); use(line); }` uses the last line twice.

### An analogy

A post room. Instead of walking each letter to the post office (one `write` per byte), letters go in a tray, and the tray is carried when full. A desk that handles urgent mail (a terminal) carries the tray at the end of every letter (a line). The complaints tray (stderr) is never left waiting. Where it stops: the tray also works backwards for incoming mail, and the clerk must remember, when switching from sending to receiving, that the tray's contents are not yet at the post office.

### How TheTaaJ does it

Streams are C, in `libc/c/stdio.c`, on top of seven calls any C program could make (`open`, `close`, `read`, `write`, `lseek`, `unlink`, `isatty`) plus `malloc`/`free`. That is what lets the whole file be tested on the host with those calls replaced. The stream:

`libc/c/stdio.c:79-102`
```c
struct _FILE {
    int descriptor;
    unsigned flags;
    unsigned char *buffer;
    size_t size;
    size_t position;
    size_t filled;
    /* The byte ungetc put back, or EOF for none. It has a place of its
     * own so that there is always room for one, wherever in the buffer
     * the reading has got to. */
    int pushed;
    /* The buffer the stream came with (setvbuf may point it at
     * another, and back), and how big. */
    unsigned char *own;
    size_t own_size;
    /* The buffer of a stream that keeps nothing: one byte. With that,
     * "not buffered" is not a special case anywhere below - a buffer of
     * one is full the moment anything is in it. */
    unsigned char single;
    /* The next of the streams fopen made: exit must find them all. */
    FILE *following;
    /* Held by the thread using the stream (see the top). */
    pthread_mutex_t lock;
};
```

The same buffer is used two ways, and the flags `READING` and `WRITING` say which:

```
 writing    buffer:  [ waiting to be sent | free            ]
                      0                  filled            size

 reading    buffer:  [ handed out | not yet read | nothing  ]
                      0        position        filled      size
```

Every writing function (`fputc`, `fputs`, `fwrite`, `printf`) ends in `put`:

`libc/c/stdio.c:311-333`
```c
static int put(FILE *stream, const void *from, size_t count)
{
    const unsigned char *bytes = from;
    size_t left = count;
    while (left > 0) {
        /* With nothing waiting and at least a buffer's worth to go,
         * copying it into the buffer first would be work for nothing. */
        if (stream->filled == 0 && left >= stream->size)
            return send(stream, bytes, left);
        size_t fits = stream->size - stream->filled;
        if (left < fits)
            fits = left;
        memcpy(stream->buffer + stream->filled, bytes, fits);
        stream->filled += fits;
        bytes += fits;
        left -= fits;
        if (stream->filled == stream->size && flush_waiting(stream) < 0)
            return -1;
    }
    if ((stream->flags & BY_LINE) && memchr(from, '\n', count) != NULL)
        return flush_waiting(stream);
    return 0;
}
```

"Unbuffered" is not a special case: `stderr`'s buffer is one byte (`single`), so the "at least a buffer's worth goes straight out" rule at the top catches every write. Whether `stdout` is a terminal is asked once, at its first write (`ASK_SCREEN`, then `isatty`), so a program that never prints never asks.

Every reading function ends in `fgetc_unlocked`:

`libc/c/stdio.c:619-631`
```c
int fgetc_unlocked(FILE *stream)
{
    if (begin_reading(stream) < 0)
        return EOF;
    if (stream->pushed != EOF) {
        int byte = stream->pushed;
        stream->pushed = EOF;
        return byte;
    }
    if (stream->position == stream->filled && refill(stream) < 0)
        return EOF;
    return stream->buffer[stream->position++];
}
```

The buffer is `unsigned char`, so byte 200 comes back as 200, not -56, and can never be mistaken for `EOF`.

`ftell` shows the "two truths" as arithmetic: the descriptor's place, plus what is waiting to be written, or minus what was read ahead:

`libc/c/stdio.c:918-928`
```c
static long ftell_unlocked(FILE *stream)
{
    /* Appending, with bytes not yet written: they will go to the end,
     * wherever the descriptor is now. */
    off_t place = lseek(stream->descriptor, 0, (stream->flags & (APPENDING | WRITING)) == (APPENDING | WRITING) ? SEEK_END : SEEK_CUR);
    if (place < 0)
        return -1;
    if (stream->flags & WRITING)
        return place + (long)stream->filled;
    return place - (long)unread(stream);
}
```

(The `APPENDING` case was a bug found by libc-test's `regression/ftello-unflushed-append`, entry 246.)

One `fprintf(stderr, ...)` should still be one write, or another program's text can land in the middle of a line on the screen. So `vfprintf` **lends** a stream with a tiny buffer 256 bytes of its own stack for the length of one call:

`libc/c/stdio.c:837-858`
```c
    /* The text arrives in pieces: for "%s: %d\n", the string, then
     * ": ", then the digits, then the new line. A stream that keeps
     * nothing would send each as a write of its own, and another
     * program's text could land between them on the screen. So for
     * the length of this call it is lent a buffer, and what one call
     * printed is one write. */
    unsigned char lent[256];
    unsigned char *its_buffer = stream->buffer;
    size_t its_size = stream->size;
    int lend = its_size < sizeof lent && stream->filled == 0;
    if (lend) {
        stream->buffer = lent;
        stream->size = sizeof lent;
    }
    int total = __taaj_format(into_stream, &target, format, arguments);
    if (lend) {
        if (flush_waiting(stream) < 0)
            target.failed = 1;
        stream->buffer = its_buffer;
        stream->size = its_size;
    }
    return target.failed ? EOF : total;
```

`fopen` asks for the stream and its buffer as **one** allocation (the buffer starts where the struct ends: `stream + 1` in C is "one whole `FILE` further on"), and asks for memory *before* opening the file, so a failed `fopen(path, "w")` has not emptied the file on its way to failing:

`libc/c/stdio.c:437-477`
```c
/* A file fopen opens gets a bigger buffer than BUFSIZ: each write that
 * empties it is one request to the file service and one commit on the
 * disk (the file service's WRITE_FROM, fileserver/src/lib.rs), and a commit costs about the
 * same for 4 KB as for 64 KB. fdopen's descriptor may be a pipe or the
 * screen, where a big buffer only holds output back: BUFSIZ there. */
#define FILE_BUFFER (64 * 1024)

FILE *fopen(const char *path, const char *mode)
{
    unsigned flags;
    int how = parse_mode(mode, &flags);
    if (how < 0) {
        errno = EINVAL;
        return NULL;
    }
    /* The stream and its buffer are one piece of memory: the buffer
     * starts where the stream ends. Asked for before the file is
     * opened, so that a "w" that cannot have a stream does not empty
     * the file on its way to failing. */
    FILE *stream = malloc(sizeof *stream + FILE_BUFFER);
    if (stream == NULL)
        return NULL; /* malloc has said why */
    int descriptor = open(path, how, 0666);
    if (descriptor < 0) {
        int reason = errno;
        free(stream);
        errno = reason;
        return NULL;
    }
    memset(stream, 0, sizeof *stream);
    stream->descriptor = descriptor;
    stream->flags = flags | ALLOCATED;
    stream->own = (unsigned char *)(stream + 1);
    stream->own_size = FILE_BUFFER;
    stream->buffer = stream->own;
    stream->size = stream->own_size;
    stream->pushed = EOF;
    new_lock(stream);
    add_opened(stream);
    return stream;
}
```

(In entry 041 the buffer was `BUFSIZ`, 4096 bytes, for every stream; files now get 64 KiB, as the comment explains. `stdin` and `stdout` keep static 4096-byte buffers, so a program that only prints never calls `malloc`.)

**At the end of the program**, text still waiting must go somewhere. `exit` is in the Rust half and the streams in the C half, so `exit` calls C's `__taaj_flush_streams` (shown in the crt0 section). `fopen` puts every stream on a linked list (`following`) so that it can be found then. `_exit` flushes nothing, on purpose.

**Threads.** Every stream has a recursive mutex, held for each whole call (`LOCKED(stream, ...)` in `stdio.c`), so two threads printing at once get whole lines. `flockfile` holds it across several calls.

### Why this way

From entry 041:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Language | C, on top of `read`/`write` | Rust: possible, but stdio needs nothing from the runtime, and in C it can be tested on the host against the host's own |
| Stream and buffer | One allocation | Two: two failures to handle, and a stream that might have no buffer |
| Unbuffered | A buffer of one byte | A flag checked in every function |
| `stderr` and `printf` | Lent a stack buffer per call | Truly unbuffered: one `fprintf` becomes several writes, and lines interleave |
| `stdout`'s mode | Asked once, at first write (`isatty`) | At start-up: a program that never prints should not ask |
| `ungetc` | Its own slot, one byte | Stepping back in the buffer: no room at position 0 |
| The end | Remembered until `clearerr`/`fseek` | Asking again each time: C says the indicator sticks |
| A failed flush | The bytes are dropped, `ferror` set | Kept: every later call would fail for ever on the same bytes |
| `fopen` order | `malloc`, then `open` | `open` first: a `"w"` that then fails has already emptied the file |
| Host test | `objcopy --redefine-syms` on the compiled object | `-D` renames (fight the headers); testing only in the booted OS (no fault injection) |

The host test deserves a sentence. `stdio.c` is compiled exactly as for TheTaaJ, then `objcopy --redefine-syms` renames symbols in the object file: names it *defines* (`fopen` becomes `taaj_fopen`) get out of glibc's way, and names it *uses* (`read` becomes `taaj_read`) now call the test's own functions. Those count calls ("1000 `fputc` is one `write`"), shorten reads and writes, and fail on demand. No `#ifdef TEST` is in the code under test.

### See it work

- On the host: `make libc-test` prints `stdio: 132 checks, all passed` (the count of entry 246).
- On TheTaaJ (`boot64-test`):

| Type | You should see |
|---|---|
| `with files cstdio check` | `streams: 52 checks, all passed` |
| `cstdio order` | `write was called second - printf was called first` |
| `cstdio lines < welcome` | `   1  Hello from the host` |
| `with files cstdio copy long ccopy` | `ccopy: 4692 bytes` |
| `cstdio end > cend` | `cend` holds `no new line, and still here`: `exit` flushed it |
| `cstdio lost > clost` | `clost` holds only `kept`: `_exit` did not flush |

### Read more

- [041 Streams: a buffer in front of a descriptor](../docs/journal/041-stdio-on-files.md)

---

## A real C program, and the recipe

### The idea

A library tested only by programs written to exercise it proves that its functions do what was meant. It does not prove that the library is *enough*. The honest test is an ordinary program, written as for any Unix, using whatever standard C it wants, and then a look at what is missing.

A second idea: the cheapest strong test of a whole stack is **differential testing**. Compile the same source for two systems, run both on the same input, and compare the outputs byte for byte. No expected values have to be written by hand. For that to work, the output must depend only on the input (no unspecified orders).

### An analogy

Checking a new kitchen by cooking a real dinner from a cookbook, not by turning each tap on once. And then cooking the same recipe in a friend's kitchen and comparing the two plates. The analogy weakens on "same plate": two programs can be equally correct and still differ (two correct sorts may order ties differently), which is why the program must be written so that ties cannot differ.

### How TheTaaJ does it

`cwords` reads text and prints the most frequent words, with a hash table that grows, `qsort`, `strtol` for `-n COUNT`, and files or standard input. It is about 200 lines of standard C. Its hash is FNV-1a:

`libc/programs/cwords.c:54-62`
```c
static unsigned long hash(const char *word)
{
    unsigned long number = 14695981039346656037ul;
    for (; *word != '\0'; word++) {
        number ^= (unsigned char)*word;
        number *= 1099511628211ul;
    }
    return number;
}
```

The multiplication overflows on purpose; for an *unsigned* type C defines that it wraps (for a signed type it would be undefined). The sort's comparison breaks ties by the word itself, so the output is fully decided by the input:

`libc/programs/cwords.c:144-151`
```c
static int by_count(const void *one, const void *other)
{
    const struct entry *a = *(const struct entry *const *)one;
    const struct entry *b = *(const struct entry *const *)other;
    if (a->count != b->count)
        return a->count > b->count ? -1 : 1;
    return strcmp(a->word, b->word);
}
```

And `strtol` is used the way that can say "that was not a number", which `atoi` cannot:

`libc/programs/cwords.c:183-190`
```c
        char *end;
        errno = 0;
        most = strtol(argv[2], &end, 10);
        /* A number, all of it a number, that fits, and at least 1. */
        if (end == argv[2] || *end != '\0' || errno == ERANGE || most < 1) {
            fprintf(stderr, "cwords: -n needs a number from 1 up, not \"%s\"\n", argv[2]);
            return 2;
        }
```

The program needed three things the library did not have: `ctype.h`, `strtol` and `qsort`. `ctype.h` is comparisons, not a table (ASCII's layout makes `isdigit` `c >= '0' && c <= '9'`), and bytes from 128 up are never letters, because text on TheTaaJ is UTF-8, where those bytes are pieces of a longer character. Inside `strtol`, overflow is checked *before* it can happen, by rearranging `value * base + digit > ULONG_MAX` so that nothing in the test itself can overflow:

`libc/c/stdlib.c:62-66`
```c
        /* value * base + digit, unless that is more than fits. */
        if (*value > (ULONG_MAX - (unsigned long)digit) / (unsigned long)base)
            too_big = 1;
        else
            *value = *value * (unsigned long)base + (unsigned long)digit;
```

`qsort` is **heap sort**, not quicksort (C does not require quicksort; the name is history):

`libc/c/stdlib.c:239-250`
```c
void qsort(void *base, size_t count, size_t size, int (*compare)(const void *, const void *))
{
    unsigned char *items = base;
    if (count < 2 || size == 0)
        return;
    for (size_t top = count / 2; top-- > 0;)
        sink(items, top, count, size, compare);
    for (size_t last = count - 1; last > 0; last--) {
        exchange(items, items + last * size, size);
        sink(items, 0, last, size, compare);
    }
}
```

Heap sort sees the array as a tree (item n's children are 2n+1 and 2n+2), makes it a **heap** (no child greater than its parent, so the greatest is at the top), then repeatedly swaps the top to the end and lets the new top sink. It takes n log n time whatever the input, uses no extra memory and no recursion. `for (size_t top = count / 2; top-- > 0;)` is the idiom for counting an unsigned number down through zero: `top >= 0` would always be true.

The test: the Makefile compiles `cwords.c` twice, for TheTaaJ and for Linux. The boot test runs TheTaaJ's copy over its own binary (54 KB, every byte value) and a text file, and the host compares the result with the Linux build's output on the same files, byte for byte.

**The recipe** is `docs/c-programs.md` (covered in the last section of this chapter): the short way (`make cput C=mine`), the long way (three commands: `clang`, `ld.lld`, `tfstool put`), what each flag is for, what a program is given, and a "what you see, what it means" table.

### Why this way

From entry 042:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What "a real program" is | One written for it, in standard C only | Porting someone else's: anything worth porting needed the keyboard, `scanf`, floats in `printf` or `stat`, none of which existed yet |
| How to test it | The same source on the host; compare outputs | Hand-written expected output: only the cases thought of |
| Test input | The program's own binary, plus text | Text only: never exercises bytes 128 and up or a table that grows |
| Ties in the output | Broken alphabetically | Left to the sort: two correct `qsort`s give two different outputs |
| `ctype` | Comparisons | A 257-entry table: faster by a hair, and 257 chances for a typo |
| `qsort` | Heap sort | Quicksort: n squared time and deep recursion on unlucky input, with a small stack |
| `strtol` and `strtoul` | One shared digit loop, two limits | Two copies: two places for the same overflow bug |

### See it work

On TheTaaJ (`boot64-test`):

| Type | You should see |
|---|---|
| `cat long \| cwords -n 3` | `301  300`, `300  line`, `300  of`, then `1200 words, 302 different` |
| `cwords -n none` | `cwords: -n needs a number from 1 up, not "none"` |
| `with readonly cwords -n 25 /bin/cwords long > cw1` | the host compares `cw1` with the Linux build's output |

On the host, `make libc-test` prints `stdlib: N checks, all the same as the host's` (7899 in entry 042).

### Read more

- [042 A real C program, and the recipe](../docs/journal/042-a-real-c-program.md)

---

## C on AArch64

### The idea

A **port** moves software to a different CPU. For a C library the usual list of CPU-specific work is: the entry point (`_start`, often assembly), the system call instruction, the stack set-up, and the ABI details of the new CPU (how arguments are passed, the size and signedness of types). Code that assumed something about the first CPU breaks on the second, often silently.

One such assumption deserves its own line: **whether plain `char` is signed is a platform choice**. It is signed on x86_64 and unsigned on AArch64 (Linux's and most AArch64 ABIs). Code that reads text should say `unsigned char` (or `u8` in Rust) and never find out.

### An analogy

Moving a house to a new country: the furniture (the C code) fits anywhere, but the plugs, the side of the road and the date format change. If all the plugs were wired through one adapter box, only the box needs replacing. Where it stops: some furniture turns out to have assumed the old date format all along (`char`'s sign), and only a careful inspection on arrival finds it.

### How TheTaaJ does it

Entry 057 found the port list empty, for two reasons. `_start` is an ordinary `extern "C"` Rust function, and the kernel passes its two numbers where the calling convention puts the first two arguments on each CPU (`rdi`/`rsi` on the PC, `x0`/`x1` on AArch64). And the library never makes a system call itself: every one goes through the `taaj` crate, which has exactly one function with a body per CPU (`svc #0` on AArch64, `syscall` on x86_64).

```
  C program            main(argc, argv)
  libc/c/*.c           printf, stdio, ctype, stdlib          C
  libc/src/*.rs        _start, write, malloc, strings...     Rust
  user/src/lib.rs      taaj::write, taaj::arguments...       Rust
  taaj::syscall6       svc #0   /   syscall                  one function per CPU
```

So the work was the build. The AArch64 flags mirror the PC's, without the red zone (an x86-64 convention AArch64 does not have):

`Makefile:2662-2673`
```make
# As TAAJ_CFLAGS. There is no red zone to switch off on this CPU; the
# floating-point and vector registers are saved per thread here too.
TAAJ_A64_CFLAGS  = --target=aarch64-unknown-none-elf -std=c11 -O2 -Wall -Wextra -Werror -ffreestanding \
                   $(TAAJ_STACK_FLAGS) -fno-pic \
                   -nostdlibinc -isystem $(LIBC_DIR)/include
# The linker would otherwise line segments up for 64 KiB pages, which
# some AArch64 systems use: 60 KiB of padding in every file. Instead the
# segments' addresses are 64 KiB apart (TAAJ_SEGMENT_SPACING: user.ld),
# which costs no padding, and a kernel with 16 or 64 KiB pages can load
# them (K205).
TAAJ_A64_SEGMENTS = --defsym=TAAJ_SEGMENT_SPACING=0x10000
TAAJ_A64_LDFLAGS = $(TAAJ_LDFLAGS) -z max-page-size=4096 $(TAAJ_A64_SEGMENTS)
```

The one line of code that changed was in `strncmp`. On the PC, `*a as u8` (casting a `c_char`, which is `i8` there) was a real conversion; on AArch64 `c_char` is `u8` and clippy called the cast redundant. The code was correct on both, but a warning that appears on one CPU only is a trap, so the line now reads the byte *as a byte* whatever `char` is: `*a.add(at).cast::<u8>()` (visible in the `strncmp` of `libc/src/string.rs:99-114`). `.cast::<u8>()` turns a `*const c_char` into a `*const u8`: the same address, read as another type.

History: in entry 057 AArch64 had no disk or shell yet, so four C programs were embedded in the kernel image behind a Cargo **feature** (`c-programs`; code marked `#[cfg(feature = "c-programs")]` exists only in builds that ask for it) and run by a self-test. Entry 060 brought the disk and shell to AArch64, and today `aarch64-keys-test` types the same C programs at the AArch64 shell that `boot64-test` types on the PC. Later entries found two more CPU differences the C library had to handle: `va_list` is an array on x86_64 but a struct on AArch64 (entry 100's `execle` bug), and `long double` is 80-bit x87 on the PC but 128-bit IEEE on AArch64 (the long double sections below).

### Why this way

From entry 057:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| C programs on AArch64 before there was a disk | Embedded in the kernel, behind a feature | Wait for the disk: the library would stay unproven on this CPU |
| Segment alignment | 4 KiB (`-z max-page-size=4096`) | The linker's 64 KiB default: 60 KB of zero padding per program |
| The `char` cast | Read through a `u8` pointer | `#[allow]` on the lint: hides the next real one too |
| A separate `build/c-aarch64` | Yes | Sharing `build/c`: one `make` would overwrite the other's `libc.a` |

### See it work

- On the host: `make cprogs-aarch64` builds `build/c-aarch64/libc.a` and the programs.
- `make aarch64-keys-test` boots AArch64 and types the C programs; it expects, among others, `library: N checks, all passed` from `clib` and `memory: 23 checks, all passed` from `cmem`.

### Read more

- [057 C on AArch64](../docs/journal/057-c-on-aarch64.md)
- [060 The same system on the other CPU](../docs/journal/060-the-same-system-on-the-other-cpu.md)

---

## Starting programs: `posix_spawn`, `waitpid` and file actions

### The idea

Unix starts programs in two steps. **`fork`** copies the running process; **`exec`** replaces the copy's program with another, keeping its open descriptors (except those marked **close-on-exec**). Between the two, the child can rearrange its descriptors (redirect output to a file, connect a pipe). The parent then **waits** (`waitpid`) and receives a **status**: the exit code shifted left by 8 bits, or the number of the signal that killed it, decoded with `WIFEXITED`, `WEXITSTATUS`, `WIFSIGNALED`, `WTERMSIG`.

**`posix_spawn`** does fork-plus-exec in one call. The rearranging is described in advance as **file actions** (`posix_spawn_file_actions_addopen`, `adddup2`, `addclose`), done in order on the new program's descriptors before it starts. Systems that cannot copy a process cheaply prefer it; so does LLVM, which uses `posix_spawn` when it exists.

### An analogy

`fork` + `exec` is photocopying yourself and then having the copy change into a different person, keeping the same keys in their pockets. `posix_spawn` is writing a job description and sending it to an agency, which hires a new person with exactly the keys the description lists. The agency analogy fits TheTaaJ very well, because there really is an agency: init.

### How TheTaaJ does it

A process on TheTaaJ cannot copy itself: `fork` fails with `ENOSYS`. Programs are started by **init**, which reads requests on its `init` service channel (chapters 06 and 08). `posix_spawn` reads the program's file into memory and sends init the same request the shell sends:

`libc/src/spawn.rs:4-10`
```rust
//! TheTaaJ starts a program as the shell does: this program reads the
//! file into a memory object (it has the files, init does not need
//! them) and asks init - the service "init" - to start it, handing down
//! some of its own handles: its standard output and error, and its
//! channel to the registry, so that the new program has the same names
//! as this one and no more. init gives it nothing of its own. A program
//! that was not given "init" cannot start another: EPERM.
```

Whether a program may start others is a **capability**: it is whether it was handed the `init` service. The shell gives it only with `with programs COMMAND`. Without it, `posix_spawn` returns `EPERM`.

What the child gets is listed at the top of `spawn.rs`: its arguments and `argv[0]`, its own file path, the current directory, the environment, the parent's services and namespace, and **every descriptor not marked close-on-exec** (entry 092). Descriptors 0 to 2 travel as handles; a file at 3 and up travels as its channel with its offset and flags, and a pipe's end as its channel, all as messages on one extra startup channel (`abi::startup::DESCRIPTORS`), which the child's `inherit()` reads into its table. No standard input is passed unless a file action gives one: a keyboard line would otherwise be read by two programs.

A **process ID** here is the parent's own number for a child, counting from 2; the real name of a process is a handle. `waitpid` waits on the child's handle and builds the Unix status:

`libc/src/spawn.rs:1551-1567`
```rust
/// What waitpid says of a child that ended with `code`: its exit code
/// in the second byte, or the signal that ended it in the first - the
/// one it was sent (abi::signal::exit_code), or the one Unix would have
/// stopped it with: SIGSEGV for a program the kernel killed for
/// breaking a rule, SIGKILL for one stopped on request (the shell's
/// `kill`), SIGPIPE for one whose reader went away.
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

**`exec` that keeps the pid.** From entry 100 until J57, TheTaaJ had no call that replaces a running program, and `execve` started the new program as a process of its own, waited for it and ended with its exit code. Since j57-5 (MaK-WSL), the kernel swaps the program in place: init prepares the next program on the process's ticket, and `PROCESS_EXEC` makes the swap:

`libc/src/spawn.rs:1416-1421`
```rust
/// The exec family (J57): this process becomes `path`, keeping its pid -
/// whoever waits for it, its parent, sees the new program end. What the
/// new program gets is what Unix's exec leaves: the arguments, the
/// environment, the current directory, every descriptor not marked
/// close-on-exec (standard input too), the signal mask and the ignored
/// signals; caught signals are back to their default.
```

`execvp` and `posix_spawnp` look a bare name up in `PATH` (with no `PATH`, in `/` then `/bin`). The list forms (`execl`, `execlp`, `execle`) are C, because they take `...`; they collect the arguments into an array for the `v` forms. Entry 100 found the classic `va_list` trap there: the helpers took a `va_list` by value. On x86_64 `va_list` is an array, so passing it passes a pointer and the caller's list moves on; on AArch64 it is a struct and is copied, so `execle` read the wrong argument as its environment. The helpers now take `va_list *`.

Since entry 099, `posix_spawn` also asks the kernel to send the parent **SIGCHLD** when a child ends (`PROCESS_NOTIFY`, in `adopt`), because init, not the parent, started it and the kernel has no parent link between programs. `waitid` gives the details.

### Why this way

From entries 077, 092 and 100:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How a program starts another (077) | `posix_spawn`: the whole request in one call | `fork` + `exec`: a process here cannot copy itself, and LLVM uses `posix_spawn` when it has one |
| Who starts it (077) | init, asked the way the shell asks | A kernel call: init already reads files into processes, hands out handles and logs |
| Who may (077) | Whoever was given the `init` service (`with programs`) | Every program: a compiler must not start anything unless the person said so |
| Where init replies (077) | On a channel the asker sends with the request | On the service channel: two programs asking at once could swap replies |
| The exit status (077) | Unix's encoding (`code << 8`, or a signal number) | The code as it is: every `WIFEXITED` in C code would be wrong |
| What a child gets (092) | Every descriptor without close-on-exec, as Unix's exec | Only 0-2 plus what file actions name: `exec 3<` scripts would not work |
| How descriptors travel (092) | One channel, one message per descriptor | One startup handle per descriptor: the kernel allows 8 startup handles and 7 are used |
| The library's own pipes (092) | Close-on-exec, the meant end given by `dup2` | Closing them in each child: there is no fork, so the child cannot close what it never knew it had |
| exec (100) | Spawn and wait, exit with the child's exact code | A kernel call replacing the image: keeping handles across it, resetting threads and memory, the loader in the kernel, all to save one process |

### See it work

On TheTaaJ:

- `with programs clang @cflags @lflags libc/programs/chello.c lib/libc.a -o bin/chello2` (from `clang-test.sh`): clang compiles, then `posix_spawn`s `/ld.lld`; the log says `[init] started /ld.lld for a program, from a file` (entry 077; chapter 13).
- `with programs ground2` (`make ground2-64-test`): `ground2: 87 checks, all passed`, among them `execvp` passing on exit code 7 and death by SIGTERM, `PATH` search, and a pipe at descriptor 3 reaching the exec'd program.
- `with programs ground` (`make ground64-test`): `waitid` sees a child exit with 5, and its SIGCHLD was handled before `waitid` returned.

### Read more

- [077 A program starts a program](../docs/journal/077-a-program-starts-a-program.md)
- [092 Descriptors for a child: inheritance, close-on-exec, here-documents and exec](../docs/journal/092-descriptors-for-a-child.md)
- [100 Std's ground, part 2](../docs/journal/100-std-ground-2.md) (exec, PATH)

---

## Pipes, redirections, `system` and `popen`

### The idea

A **pipe** is a one-way byte stream between two descriptors: what is written to the write end can be read from the read end. A shell builds `a | b` by making a pipe, giving its write end to `a` as standard output and its read end to `b` as standard input. Two rules make pipes work:

- the reader sees the end of the stream only when **every** write end is closed, in every process that holds one (which is why close-on-exec matters: a child that inherits a write end of its own input never sees the end);
- writing to a pipe nobody reads fails with `EPIPE` (and on Unix also sends SIGPIPE).

A **redirection** (`> file`, `< file`, `2>&1`) gives a child a file, or a copy of another descriptor, as one of its standard streams. **`system(command)`** runs a command line and waits; **`popen(command, "r")`** runs one with a pipe to the caller, returned as a `FILE`.

### An analogy

A pipe is a hose between two buckets. The person at the far end knows the water has stopped for good only when everyone holding the near end has let go. Redirection is pointing the hose into a different bucket before turning the tap on.

### How TheTaaJ does it

A pipe is a **channel** (chapter 07): exactly what a program's standard output already is. So a pipe end can be given to a program as its output or input, and the program cannot tell it from any other:

`libc/src/pipes.rs:1-19`
```rust
//! Pipes: `pipe`, and what a descriptor is when it is one end of a
//! stream channel - a pipe's, or one handed to a program by whoever
//! started it.
//!
//! A pipe here is a channel, the same kind of thing a program's standard
//! output already is: what is written on one end is stream DATA
//! messages (abi::stream), read from the other. So the write end of a
//! pipe can be given to a program as its standard output, the read end
//! as its standard input (spawn.rs), and the program cannot tell it from
//! any other output or input.
//!
//! An end is shared by every descriptor `dup` made of it, and its handle
//! is closed when the last of them is: the reader sees the end of the
//! stream only once every write end - in this program and in any it
//! gave one to - is closed. That is Unix's rule too, and why a program
//! that hands a pipe's write end to another closes its own.
//!
//! Writing to a pipe nobody reads fails with EPIPE (no SIGPIPE: signals
//! reach a program here only from itself).
```

`write` to a pipe end waits for room, unless the end is non-blocking (below); a closed peer becomes `EPIPE`:

`libc/src/pipes.rs:202-211`
```rust
pub(crate) fn write(end: &WriteEnd, bytes: &[u8]) -> isize {
    if end.nonblocking.load(Ordering::Relaxed) {
        return write_now(end, bytes);
    }
    match taaj::write_to_stream(end.channel.0, bytes) {
        Ok(()) => bytes.len() as isize,
        Err(Error::PeerClosed) => fail(EPIPE),
        Err(_) => fail(EIO),
    }
}
```

**Non-blocking ends** (pipe-nonblock-1). Event loops such as libuv's set **`O_NONBLOCK`** on their pipes: then a call that would wait fails with `EAGAIN` ("try again") instead, and `poll` says when to try again. The flag lives on the end, so every descriptor `dup` made of it shares it, as POSIX's *open file description* does; `fcntl(F_SETFL)`, `pipe2(fds, O_NONBLOCK)` and `ioctl(FIONBIO)` set it. A channel already answers the two questions without waiting: whether a message is there (`taaj::poll`), and whether a send would find room (`abi::wait::WRITABLE`; a send itself never waits, a full queue is `QueueFull`). So nothing in the kernel changed:

- a read with nothing there: `EAGAIN`; after the last writer closed, 0 as always;
- a write into a full pipe: `EAGAIN` if nothing fitted, else the bytes that did, a **partial write**. One message holds up to `DATA_MAX` bytes, `fpathconf`'s `_PC_PIPE_BUF`, so a write that size or smaller goes all or none, POSIX's rule for `PIPE_BUF`. A pipe holds 64 KiB, as Linux's does (`abi::stream::CAPACITY`, pipe-capacity-1): its channel is made a *stream channel* (`abi::channel_flags::STREAM`), whose room the kernel counts in bytes, and a small write joins the last message waiting, whole. Before, a pipe held `abi::CHANNEL_QUEUE_MAX` (32) messages, so 32 writes of one byte filled it;
- `poll` says `POLLOUT` for a write end only while its queue has room, and waits for room with `WRITABLE` (before, it said writable always, and a loop of non-blocking writes would have spun on `EAGAIN`).

(A program whose *standard output's* reader has gone is ended by the runtime, and `waitpid` reports that as SIGPIPE through `abi::NO_READER`, shown in `status_of` above.)

**A file as a child's standard output.** posix_spawn returns at once and the parent has no thread to copy bytes with, so who writes the child's output into the file? Entry 079's answer: the **file service** itself. `STREAM_OUT name keep` hands the service one end of a channel; it appends every DATA message on it to the file until it closes. `STREAM_IN` is the other direction. The service writes every waiting stream message before it answers any other request, so `prog > f; cat f` never reads half of `f`. The C library's `standard_for` does the file actions in order on what would be the child's descriptors, and turns a file at 0, 1 or 2 into such a stream.

**`system` and `popen`** split a command line with the same word rules as the shell (`words.rs`), run a plain pipeline with `|`, `<`, `>`, `>>`, `2>`, `2>&1` themselves through `posix_spawnp`, and hand anything more (`;`, `&&`, `$VAR`, wildcards) to `/bin/sh -c`, libc's own shell (`sh.rs`; chapter 11).

**The environment** travels in init's request after the arguments (`abi::init::ENVIRONMENT`), and `_start` makes it `environ`.

### Why this way

From entry 079:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who writes a redirected output into its file | The file service, from a channel it is given (a stream) | The parent copying: posix_spawn returns at once, and the parent has no thread to copy with. The child's C library opening the file: then only C programs could be redirected, not `cat` |
| A pipe | A channel, as stdout already is | A new kernel object: a channel already queues, blocks the writer when full, and says when the other end closes |
| When a stream's bytes reach the file | Before the service answers the next request | Whenever: `prog > f; cat f` could read half of `f` |
| `system`'s syntax | Pipes and the common redirections; the rest to `sh` | A shell inside `system`: a large job (the shell came later, entries 081-082) |
| Where the environment travels | In init's request | A handle of its own: one more startup flag for a few short strings |

### See it work

`make pipe64-test` (and `aarch64-pipe-test`) boots TheTaaJ with `pipes.c` on the disk. Typed: `with programs pipes`, expected `pipes: N checks, all passed` (102 in entry 092): a child's output through a pipe, its input through one, `2` as a copy of `1`, a writer stopped when its reader goes, files through file actions, `system` with pipes and redirections, `popen`, and the environment. Then `with programs make` runs a Makefile whose recipes use `<`, `>`, `|` and `2>&1`.

### Read more

- [079 Pipes and redirections](../docs/journal/079-pipes-and-redirections.md)
- [092 Descriptors for a child](../docs/journal/092-descriptors-for-a-child.md)

---

## `poll` and `select`

### The idea

A program reading two pipes (a child's output and its errors) cannot block on one: if the child fills the other first, both wait for ever. **`poll(fds, n, timeout)`** waits until any of several descriptors is ready (readable: `POLLIN`; writable: `POLLOUT`; the other end gone: `POLLHUP`; an error: `POLLERR`; not open: `POLLNVAL`), or until a timeout. **`select`** is the older form of the same with bit sets. POSIX says both end with `EINTR` when a signal handler runs, and are never restarted.

On Linux, readiness is the kernel's business, because the kernel holds the pipe's buffer.

### An analogy

A receptionist watching several phone lines at once, picking up whichever rings first, instead of staring at one phone. With a rule: if the fire alarm goes (a signal), stop watching and report it.

### How TheTaaJ does it

TheTaaJ's kernel knows channels, not descriptors. A pipe's bytes are half in libc (bytes already received from a message, not yet read) and half in the kernel (messages not yet received). Only libc holds both halves, so `poll` is in libc. It asks each descriptor whether it is ready, and if none is, it waits on the channels behind those that could become ready, then asks again:

`libc/src/poll.rs:66-110`
```rust
fn now(fd: c_int) -> Now {
    let readable = |(bytes, ended): (bool, bool)| {
        (if bytes { READ } else { 0 }) | (if ended { POLLHUP } else { 0 })
    };
    match open_at(fd) {
        None => Now { revents: POLLNVAL, wait_on: None, unknown: false },
        Some(Open::Input) => match input_ready() {
            Some((state, handle)) => Now { revents: readable(state), wait_on: handle.map(|h| [h, abi::wait::READY]), unknown: false },
            None => Now { revents: 0, wait_on: None, unknown: true },
        },
        Some(Open::PipeRead(end)) => match end.ready() {
            Some(state) => Now { revents: readable(state), wait_on: Some([end.channel.0, abi::wait::READY]), unknown: false },
            // Being read: its channel still says when something comes.
            None => Now { revents: 0, wait_on: Some([end.channel.0, abi::wait::READY]), unknown: true },
        },
        Some(Open::PipeWrite(end)) => {
            // Nothing is sent back on a pipe: a write end that is
            // "ready" to receive has a closed peer. Otherwise writable
            // while its queue has room for a message (DATA_MAX bytes,
            // PIPE_BUF's and more) - else waited for (pipe-nonblock-1:
            // it said writable always, and a loop of O_NONBLOCK writes
            // would spin on EAGAIN).
            let channel = end.channel.0;
            if matches!(taaj::poll(&[channel]), Ok(Some(_))) {
                Now { revents: POLLERR, wait_on: None, unknown: false }
            } else if crate::pipes::writable_now(&end) {
                Now { revents: WRITE, wait_on: None, unknown: false }
            } else {
                Now { revents: 0, wait_on: Some([channel, abi::wait::WRITABLE]), unknown: false }
            }
        }
        Some(Open::Output | Open::Error) => Now { revents: WRITE, wait_on: None, unknown: false },
        Some(Open::File(_)) => Now { revents: READ | WRITE, wait_on: None, unknown: false },
        // K49: what the socket says. Another thread in it (accept, a
        // read): looked at again soon.
        Some(Open::Socket(socket)) => match socket.try_lock() {
            Some(mut socket) => {
                let ready = socket.ready();
                let revents = (if ready.readable { READ } else { 0 }) | (if ready.writable { WRITE } else { 0 }) | (if ready.hung_up { POLLHUP } else { 0 });
                Now { revents, wait_on: ready.wait_on, unknown: false }
            }
            None => Now { revents: 0, wait_on: None, unknown: true },
        },
    }
}
```

Two details. A pipe's read end "ready" check **takes in** any message already waiting (there is no "peek" on a channel), which makes `POLLIN` exact: an empty message wakes the wait but is not readiness. And the timeout is measured on the CPU's counter in nanoseconds, not in timer ticks: entry 100 found that "three ticks" could pass in well under 30 ms under QEMU, where ticks arrive late and then in bursts. (In entry 100 a socket was always "ready"; the network work K49 and K64 made sockets answer properly, as the code shows.)

Entry 100 also added what an unwinder and Rust's std look for: `dl_iterate_phdr` (calls back exactly once, for the one static program, with its program headers), `getauxval` (answers made up from what the kernel gives: page size 4096, `AT_RANDOM` from `getrandom`), `dlopen(NULL)` and a `dlsym` that honestly finds nothing, and the pthread attributes with `pthread_getattr_np`.

**Later, for a program linked with libc.so** (shlib-6 to shlib-8): `dl_iterate_phdr` reports every object of every image; `dlsym` and `dladdr` read each object's own symbol table where it is mapped; and `dlopen` loads a library the program was not linked with. libc hands imaged the process's images, imaged links the library against them (`Load`, protocol 2), the kernel maps the late image all or nothing (`PROCESS_MAP_IMAGE`, chapter 6), and libc runs its constructors once under the dlopen lock and registers its destructors for exit. Only `/system/lib` names are loaded; dlclose unloads nothing. A late library's thread-locals go in a 1 KiB reserve every thread's area keeps in such a program (shlib-9), copied into every thread before the library's constructors run. `dlsym(RTLD_NEXT, name)` finds the next definition after the caller's object, as a wrapper of `malloc` or `open` needs; `dlsym` is the one C function of the family (`libc/c/dlfcn.c`), because only the compiler knows the caller's address. A program linked whole still loads nothing, and its `dlsym` still says no. Details: `docs/shared-libraries.md` §3k.

### Why this way

From entry 100:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where poll lives | In libc | In the kernel: it has no idea what a descriptor is, and should not |
| Pipe readiness | Take waiting messages in | Peek: there is no peek on a channel; taking in is what `read` would do next anyway |
| A signal | `EINTR`, never restarted (a new `object_wait_or_signal`) | Restarting as other waits do: POSIX says poll and select are never restarted |
| Timeouts | A deadline on the CPU's counter | A tick count: under emulation, ticks come late and then all at once |
| `dlsym` | Says no | Keeping the symbol table in memory: every program would pay its size for a call almost nothing makes |

### See it work

`make ground2-64-test` (and `aarch64-ground2-test`): `with programs ground2` runs 87 checks, among them "a poll with no timeout wakes when another thread writes", "a SIGALRM handler ends poll with EINTR", POLLHUP after the writer closes, POLLERR when the reader has gone, select's 30 ms timeout, and a child started with the pipe's write end at 3 writing after 200 ms.

### Read more

- [100 Std's ground, part 2: poll and select, dl_iterate_phdr, pthread attributes, exec with PATH, directory descriptors, zlib](../docs/journal/100-std-ground-2.md)

---

## Random numbers

### The idea

There are two kinds of "random" in a C library. **Pseudo-random** generators (`rand`, `random`, the `drand48` family) produce a fixed sequence from a seed: fine for a simulation, worthless for secrets, because anyone who knows the seed knows every number. **Cryptographically secure** randomness (`getrandom`, `getentropy`, BSD's `arc4random`) must be unpredictable even to someone who has seen earlier output. It comes from the kernel, which gathers **entropy** (unpredictability) from hardware sources and timing jitter, and stretches it with a cryptographic generator.

One classic bug: `arc4random() % 6` favours small numbers whenever 2^32 is not a multiple of 6. The fix is **rejection sampling**: throw away the few values that cause the bias.

### An analogy

`rand()` is a book of numbers printed in advance: open it at page "seed" and read on. `getrandom` is drawing from a well-shuffled deck that is reshuffled with fresh dust from the air (hardware noise) all the time. Where it stops: a reshuffled deck can still be predicted by someone who watched the shuffle; a good generator is designed so that watching the output tells you nothing about the state.

### How TheTaaJ does it

The kernel's generator is ChaCha20 (RFC 8439), seeded at boot from the CPU's random instruction if it has one (RDSEED/RDRAND, or RNDR on AArch64), 256 timings of a small memory loop, and the date, and stirred at every timer tick. Each request replaces the generator's key ("fast key erasure"), so reading the kernel's memory later cannot recover bytes already handed out. Entry 099 states that the design follows well-reviewed ones but that nobody has reviewed this one as a cryptographer would. The details are kernel work (chapter 16); the C library's side is thin:

`libc/src/random.rs:1-6`
```rust
//! Random bytes: `getrandom`, `getentropy` and BSD's `arc4random`
//! family, all from the kernel's generator (RANDOM; the kernel's
//! random.rs and chacha.rs say how it is made).
//!
//! None of these blocks or fails for want of entropy: the kernel seeds
//! its generator before the first program starts.
```

`arc4random_uniform` shows the rejection step:

`libc/src/random.rs:88-104`
```rust
/// `arc4random_uniform(bound)`: a random number below `bound`, every one
/// equally likely (0 for a bound below 2). Plain `arc4random() % bound`
/// would favour the small numbers whenever 2^32 is not a multiple of
/// `bound`; the numbers below 2^32 mod bound are thrown away instead.
#[no_mangle]
pub extern "C" fn arc4random_uniform(bound: u32) -> u32 {
    if bound < 2 {
        return 0;
    }
    let skip = bound.wrapping_neg() % bound; // 2^32 mod bound
    loop {
        let value = arc4random();
        if value >= skip {
            return value % bound;
        }
    }
}
```

`bound.wrapping_neg()` is `2^32 - bound` in 32-bit arithmetic, and `(2^32 - bound) % bound` equals `2^32 % bound`: the count of values to skip, computed without a 64-bit number.

The pseudo-random families (`random`, `srandom`, `drand48`, ...) are musl's, added in entry 204. Users of the secure kind in the library itself: `mkstemp`'s names, the stack protector's guard, `getauxval(AT_RANDOM)`, and C++'s `std::random_device` (entry 246).

Entry 099 delivered three other things Rust's std needed, which belong to chapter 05 but show up in the C library: **native thread-local storage** (each thread's copy of `_Thread_local` variables laid out from the program's PT_TLS template, below the thread pointer on x86_64 and after a 16-byte block on AArch64), **signal stacks** (`sigaltstack`, so a stack overflow's SIGSEGV handler has somewhere to run), and **SIGCHLD** through `PROCESS_NOTIFY`.

### Why this way

From entry 099:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The generator | ChaCha20 for both mixing and output | A hash of the samples: ChaCha20 needs no special instructions and is checkable against RFC 8439's vectors |
| Blocking | Never | Linux's "block until enough entropy": estimating entropy is guesswork, and a program blocked at boot is worse than useless |
| SIGCHLD | `PROCESS_NOTIFY(handle, signal)` | A parent pointer in the kernel: init would be everyone's parent |

### See it work

`make ground64-test` (and `aarch64-ground-test`) boots twice. On QEMU's default CPU, the kernel must log `[random] seeded from 256 timings (no random instruction on this CPU)`; with `-cpu max`, `[random] seeded from 8 numbers from RDSEED and 256 timings` (RNDR on AArch64), and `ground random` must print different bytes on the two boots. `with programs ground` checks, among 51 things, that a megabyte from `getrandom` has half its bits set and that `arc4random_uniform(6)` gives each face between 800 and 1200 times in 6000 draws.

### Read more

- [099 Std's ground, part 1: random numbers, real thread-local storage, signal stacks, SIGCHLD](../docs/journal/099-std-ground-1.md)
- [204 The small missing pieces](../docs/journal/204-missing-small.md) (`random`, `drand48`)

---

## `mmap` and `mprotect` from C

### The idea

`mmap` asks for a range of address space, either anonymous (zeroed memory) or backed by a file. `mprotect` changes what may be done with pages (read, write, nothing), and `munmap` gives them back. Allocators and compilers map big arenas and rely on paying only for the pages they touch. Chapter 04 explains pages, reservations and protection in the kernel.

### An analogy

Booking a whole hotel floor but paying only for the rooms you sleep in, and being able to lock some rooms.

### How TheTaaJ does it

`libc/c/mmap.c` turns these calls into the kernel's memory calls, through small Rust functions in `memory.rs` (`__taaj_reserve`, `__taaj_protect`, `__taaj_discard`, `__taaj_unmap`):

`libc/c/mmap.c:1-14`
```c
/* mmap.c - memory mappings (sys/mman.h says what they are here and
 * what they cannot do).
 *
 * Every mapping is reserved memory from the kernel (MEMORY_RESERVE,
 * through __taaj_reserve in memory.rs): address space whose pages get
 * zeroed memory only when first touched. So a program may map 1 GiB
 * and pay for the pages it uses - what allocators and compilers that
 * mmap big arenas count on - and munmap gives every page back. A file
 * is read into such memory: a copy - for MAP_SHARED with PROT_WRITE,
 * one written back to the file on msync, munmap and exit. mprotect, madvise's
 * MADV_DONTNEED and munmap of part of a mapping are the kernel's
 * MEMORY_PROTECT and MEMORY_DISCARD on that memory. A private mapping
 * of a file one may read is instead a sealed memory object mapped
 * copy-on-write (K201, map_private below). */
```

### Why this way

The reasons are chapter 04's (reserved memory, copy-on-write objects). From the C library's side, the one recorded choice is in this comment: a file mapping is a *copy* of the file read into reserved memory, written back on `msync`, `munmap` and `exit`, because the file service has no shared page cache to map from.

### See it work

`make bigmem64-test` uses deep stacks and large reservations; `clib` and `ground2` use `mmap` among their checks. Details are in chapter 04.

### Read more

- Chapter [04-memory](04-memory.md).

---

## Measuring the library: libc-test

### The idea

A library's own tests show that it does what its author meant. A **conformance suite**, written by someone else against the standard, shows where the author's idea of the standard was wrong or incomplete. libc-test is musl's suite: 419 small C programs in four groups. `api` tests only compile (does the header declare what POSIX says?), `functional` and `regression` run, and `math` checks hundreds of thousands of tabulated values per function, including which **exception flags** each result raises.

A test that does not compile counts as a failure. For a young library that is most of the information: the compiler's first complaint names the missing header or function.

### An analogy

A driving test set by a stranger. You thought you could drive; the examiner's checklist finds the mirror you never check.

### How TheTaaJ does it

`tools/conformance.py` builds every test with TheTaaJ's flags and `libc.a`, unchanged, puts them on a disk with a small runner (`tools/ctrun.c`), and boots TheTaaJ; the runner starts each test, with a time limit, and prints one line a result on the serial log. The script then compares with a **baseline** kept in the tree:

`tools/conformance.py:25-30`
```python
Results, one line a test, `<dir>/<name> <result> <detail>`:
  pass                exited 0
  fail CODE           exited with CODE (what it printed is in the log)
  crash SIGNAL        ended by a signal
  timeout             still running after ctrun's limit, killed
  build               did not compile or link
```

The rule that makes it useful is in the header of the same file: the test fails if a test that passed in the baseline (`tools/conformance-x86_64.txt`, `tools/conformance-aarch64.txt`) fails now. So the rate may only go up, and each entry that raises it updates the baseline. Four tests need a dynamic linker, which TheTaaJ does not have, and are left out of the rate.

The first run (entry 197) gave 12.9% on x86_64 and 13.1% on AArch64. 344 of the tests did not compile, and one header alone, `<fenv.h>`, stopped all 199 math tests. The table is the history of the rest of this chapter (x86_64, AArch64):

| Entry | What was added | x86_64 | AArch64 |
|---|---|---|---|
| 197 | the suite, first run | 12.9% | 13.1% |
| 198 | `fenv.h` | 28.4% | 39.9% |
| 199 | hexadecimal floats | 29.4% | 40.6% |
| 200 | math exception flags | 38.7% | 49.6% |
| 201 | the rest of `math.h` | 59.7% | 58.5% |
| 204 | `search.h`, `strtok`, temporary files | 63.5% | 62.3% |
| 205 | wide characters, UTF-8 locale | 66.1% | 64.9% |
| 206 | `scanf` from streams | 66.6% | 65.4% |
| 209 | long double to the last bit | 66.8% | 65.6% |
| 212 | `regex.h`, `iconv.h` | 69.2% | 68.0% |
| 215 | C11 threads, `nftw`, `syslog`, `ioctl` | 69.7% | 68.5% |
| 216 | `complex.h` | 70.2% | 69.0% |
| 217 | `wordexp` | 70.6% | 69.5% |
| 246 | C++'s needs (wide printf, `fseeko`) | 71.4% | 70.2% |

The baselines in the tree today hold 301 of 419 on x86_64 (71.8%) and 296 (70.6%) on AArch64, the rate being passes over the 415 tests that do not need a dynamic linker (entry 277 made `functional/wordexp` pass). What is left is mostly things TheTaaJ deliberately does not have (`fork`, a dynamic linker, System V shared memory) or belongs to other parts of the system.

The suite also found a system bug outside the library: on AArch64, a test that used up all memory starved the disk driver, which then stopped answering (entry 197). Tests that exhaust memory now run last.

### Why this way

From entry 197:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which suite | libc-test (musl's) | Open POSIX test suite: much of it is about processes and signals TheTaaJ does differently; libc-test is about the library |
| The tests | Unchanged | Patched to fit: then the rate measures the patches |
| A test that does not build | A failure, its first error kept | Left out: most of what is missing would be invisible |
| Watching | A baseline; any lost pass fails the test | A number to beat: a gain in one place could hide a loss in another |
| Tests needing a dynamic linker | Left out of the rate | Counted: they can never pass on a system with static programs only |

### See it work

- `make conformance64-test` (x86_64) and `make aarch64-conformance-test`: build all 419, boot, run, compare. The last line is `conformance64-test passed`; the results are in `build/conformance/`.
- With `CONFORMANCE_UPDATE=1` in the environment, the baseline becomes this run's results. Only done when the rate went up.

### Read more

- [197 libc-test on TheTaaJ: the C library's first pass rate](../docs/journal/197-conformance.md)

---

## The floating-point environment: `fenv.h`

### The idea

Floating-point hardware has state beyond its registers. The **rounding mode** decides which neighbour an inexact result goes to (nearest, up, down, toward zero). The **exception flags** are five sticky bits set by operations: *inexact* (the result was rounded), *underflow* (tiny and rounded), *overflow*, *divide-by-zero* (an exact infinity from finite numbers, like `1/0` or `log(0)`), and *invalid* (no sensible answer: `0/0`, `sqrt(-1)`). Sticky means an operation sets a flag and nothing but a program clears it. `fenv.h` is C's interface: `fesetround`, `fegetround`, `feclearexcept`, `feraiseexcept`, `fetestexcept`, and saving and restoring the whole environment.

The usual pattern: clear the flags, compute, test them.

```c
feclearexcept(FE_ALL_EXCEPT);
double r = sqrt(2.0);
if (fetestexcept(FE_INEXACT))
    puts("the root of 2 is not a double");
```

### An analogy

A set of tell-tale lights on a car dashboard that come on and stay on (the flags), and a gearbox setting (the rounding mode). The library's job is to read the lights and move the lever, on whatever car it is in.

### How TheTaaJ does it

`libc/c/fenv.c` talks to the hardware directly. The x86_64 complication is that the PC has **two** floating-point units:

`libc/c/fenv.c:1-19`
```c
/* fenv.c - the floating-point environment (fenv.h): the hardware's
 * rounding mode and exception flags, read and written directly.
 *
 * x86_64 has two units, each with its own: SSE (float and double, MXCSR)
 * and the x87 (long double, its control and status words). The flags a
 * program tests are both units' together; a flag is raised, and a saved
 * set put back, in MXCSR alone - the x87's flags can only be cleared,
 * not set, without rewriting its whole environment - which fetestexcept,
 * reading both, cannot tell apart. Rounding is set in both.
 *
 * AArch64 has one: FPCR (rounding in bits 22-23, the traps, off) and
 * FPSR (the flags in bits 0-4).
 *
 * Nothing traps: every exception stays masked, as at a program's start,
 * so raising one only sets its flag. musl's fenv does the same, and the
 * constants are musl's for each CPU. */
```

So on the PC a flag "is up" if either unit has it, which the three core functions show:

`libc/c/fenv.c:65-84`
```c
int feclearexcept(int excepts)
{
    excepts &= FE_ALL_EXCEPT;
    int x87 = x87_status() & FE_ALL_EXCEPT;
    if (x87 & excepts)
        clear_x87(x87 & ~excepts);
    set_mxcsr(mxcsr() & ~(unsigned int)excepts);
    return 0;
}

int feraiseexcept(int excepts)
{
    set_mxcsr(mxcsr() | (unsigned int)(excepts & FE_ALL_EXCEPT));
    return 0;
}

int fetestexcept(int excepts)
{
    return (int)((x87_status() | mxcsr()) & (unsigned int)(excepts & FE_ALL_EXCEPT));
}
```

`clear_x87` can only clear all of the x87's flags at once; the ones to keep are passed on and set again in MXCSR. Rounding goes into both units: the x87 control word's bits 10-11, and MXCSR's bits 13-14, which is why the mode is shifted left by 3:

`libc/c/fenv.c:92-99`
```c
int fesetround(int round)
{
    if (round != FE_TONEAREST && round != FE_DOWNWARD && round != FE_UPWARD && round != FE_TOWARDZERO)
        return -1;
    set_x87_control((unsigned short)((x87_control() & ~FE_TOWARDZERO) | round));
    set_mxcsr((mxcsr() & ~(FE_TOWARDZERO << 3)) | ((unsigned int)round << 3));
    return 0;
}
```

This is only possible because each thread has its own copy of these registers: the kernel saves them with a thread's floating-point state (`fxsave64` on x86_64, FPCR and FPSR on AArch64; chapter 05). Before entry 069 C was compiled with `-mgeneral-regs-only` and could not use floating point at all.

### Why this way

From entry 198:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Traps | All masked; raising only sets a flag | Unmasked traps: a signal per inexact result; no portable C program expects it |
| Raising an x87 flag | Set in MXCSR instead | Rewriting the x87 environment (`fldenv`) for one bit: slow, and `fetestexcept` reads both anyway |
| Constants | musl's, per CPU, `#error` for any other | Made-up portable numbers: each function would translate them every call |
| Missing `copysignl`, `scalbnl` (found by linking the math tests) | Added from `fabsl` and `ldexpl` | Left for later: 166 tests failed to link on these two |

### See it work

`make conformance64-test`: libc-test's `math/fenv` passes on both CPUs. In entry 198 the rate went from 12.9% to 28.4% (x86_64) and 13.1% to 39.9% (AArch64), almost all of it in math.

### Read more

- [198 fenv.h: the floating-point environment](../docs/journal/198-fenv.md)

---

## Hexadecimal floating point

### The idea

`0.1` in decimal has no exact binary value, so writing a double in decimal is always an approximation, and reading it back relies on correct rounding both ways. **Hexadecimal floating point** writes the bits themselves: `0x1.8p3` is 1.8 in hex (1.5) times 2 to the 3rd, which is 12. C99 asks `printf` to write it (`%a`) and `strtod` to read it. Test suites and math tables are full of these, because they say a value to the last bit.

Reading hex is still rounding, when the text has more digits than the type keeps. Correct rounding to nearest, ties to even, needs three facts about what is cut off: the first cut bit (the **half**), whether any later cut bit is 1 (the **sticky** bit), and the last kept bit (for ties).

### An analogy

Writing a date as "2026-12-07" instead of "early December": nobody has to guess.

### How TheTaaJ does it

Before entry 199, `%a` printed the letters `%a` and `strtod("0x1p4")` gave 0, because decimal parsing was Rust's `core`, which has no hex. Now `format.c` takes every number apart into sign, kind, exponent and fraction bits (from a double, from the x87's 80-bit long double, or from AArch64's 128-bit one) and prints in musl's style (`0x1.8p+3`). `float.c` reads the digits into a 128-bit integer, keeping only a sticky bit for digits past that, and rounds once:

`libc/c/float.c:106-140`
```c
/* `h` rounded to `precision` bits, the last of them worth at least
 * 2^lowest (a subnormal's): *mantissa times 2^*exponent. 0 if it is 0. */
static int round_hex(const struct hex *h, int precision, long lowest, u128 *mantissa, long *exponent)
{
    u128 m = h->digits;
    if (u128_is_zero(m))
        return 0;
    int length = u128_top(m) + 1;
    long e = h->exponent;
    long drop = length - precision;
    if (e + drop < lowest)
        drop = lowest - e;
    if (drop > 0) {
        int sticky = h->sticky;
        int half;
        u128 kept;
        if (drop >= 128) {
            /* m is not 0: past 128, all of it is below the half. */
            sticky |= drop > 128 ? 1 : !u128_is_zero(u128_low(m, 127));
            half = drop == 128 ? u128_bit(m, 127) : 0;
            kept = u128_of(0);
        } else {
            kept = u128_shr(m, (int)drop);
            half = u128_bit(m, (int)drop - 1);
            sticky |= !u128_is_zero(u128_low(m, (int)drop - 1));
        }
        if (half && (sticky || u128_bit(kept, 0)))
            kept = u128_add1(kept);
        m = kept;
        e += drop;
    }
    *mantissa = m;
    *exponent = e;
    return 1;
}
```

Read the last `if` as the rule: round up if the cut-off part is more than half (`half && sticky`), or exactly half and the kept number is odd (`half && last bit`): ties go to even. `lowest` handles **subnormals**: numbers so small that the exponent cannot go lower and bits are lost from the precision instead, so `drop` grows.

`u128` is not the compiler's `unsigned __int128` but a type from `libc/c/u128.h`: the compiler's own where it has one, two 64-bit halves where it has not, because TCC, which builds this file on TheTaaJ, has no 128-bit integers (found by the night test; chapter 13).

### Why this way

From entry 199:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Output style | musl's: always a leading 1, subnormals too | glibc's `0x0.` subnormals: libc-test expects musl's, and both are allowed |
| One printer | One unpacking for double and both long doubles | One printer per type: three copies of the rounding |
| Digits past 128 bits | Only a sticky bit | A big number: nothing beyond the half and sticky can change the result |
| Rounding | Once, at the end | Per digit: double rounding gives wrong last bits |
| x87 invalid encodings | Printed as `nan` | As numbers: the hardware treats them as NaN |

### See it work

- `make libc-test`: `format: N checks, all the same as the host's printf`, with `%a` under every flag, width and precision for random doubles.
- A C program `printf("%a %.1a %La\n", 0.1, 1.96875, 1.0L)` prints `0x1.999999999999ap-4 0x2.0p+0 0x1p+0`, and `strtod("0x1.8p3", NULL)` is 12.

The bigger payoff was indirect: every math test failure now printed its numbers readably, which is what the next two entries worked from.

### Read more

- [199 Hexadecimal floating point](../docs/journal/199-hex-float.md)

---

## Math flags and edge cases

### The idea

A math function has to give the right number and also raise the right flags: `log(0)` must raise divide-by-zero, a tiny `sin(x)` underflow, `sqrt(2)` inexact. Two things in a modern toolchain work against that. A compiler that knows the operands may compute a result in advance (**constant folding**), and the flag the real operation would have raised is gone. And an ordinary comparison `a < b` is, under strict floating-point rules, a *signalling* comparison: a NaN operand raises "invalid".

### An analogy

A clerk who, to save time, stamps "approved" on forms they have already guessed the answer to, and so never logs that a form was odd.

### How TheTaaJ does it

Entry 200 found that musl's `log1p(-1)` returns `x/0.0` to raise divide-by-zero, and clang, knowing `x` is -1, folded that to a constant. The fix is a compiler flag on the library's whole C half: `-ffp-exception-behavior=strict`, which tells clang that flags are visible effects. That in turn made `<` signalling, so the library's own NaN-capable comparisons became `isless`, `isgreater` and the rest (the quiet comparisons).

TheTaaJ's own functions in `math.c` raise their flags by doing an operation that raises it, through `volatile` so that no compiler can fold it:

`libc/c/math.c:362-379`
```c
/* The exception flags, raised as the hardware raises them: by an
 * operation that does what the flag says. `volatile` keeps a compiler
 * (clang, or TCC on TheTaaJ) from working the answer out first, and the
 * flag with it. (fenv.h's feraiseexcept would do too, but is assembly
 * per CPU; these are the same C everywhere.) */
static void raise_inexact(void)
{
    volatile double one = 1.0, tiny = 0x1p-80;
    volatile double sum = one + tiny;
    (void)sum;
}

static void raise_underflow(void) /* and inexact, as an underflow is */
{
    volatile double tiny = 0x1p-1000;
    volatile double product = tiny * tiny;
    (void)product;
}
```

Other fixes in that entry: `sqrt` now says inexact and honours the rounding mode; `nearbyint` is `rint` without the inexact flag (their only difference); `fmin(+0, -0)` is -0 (IEEE 754-2019 and musl; glibc returns the first argument, so the host test writes that case down); and the float functions, which are made from their double twins in `floats.c`, now raise underflow when the double result was not tiny but the float is.

### Why this way

From entry 200:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Keeping flags through the compiler | `-ffp-exception-behavior=strict` on all of libc's C | `maytrap`: still lets folding drop flags; per-function pragmas: easy to miss one |
| Comparisons that may see NaN | `isless` and kin | `<`: signals invalid under strict rules |
| Raising flags in TheTaaJ's code | A `volatile` operation | `feraiseexcept`: per-CPU assembly, and the same C must build under TCC |
| `fmin` of opposite zeros | -0 (IEEE 754-2019) | glibc's first argument: C leaves it open, and the newer standard says -0 |

### See it work

`make libc-test`: `math.c`'s checks against glibc (150,135,396 in entry 200) and libm's (45,602,992), none off. `make conformance64-test`: in entry 200 the rate went from 29.4% to 38.7% (x86_64) and 40.6% to 49.6% (AArch64).

### Read more

- [200 math.h's exception flags and edge cases](../docs/journal/200-math-flags.md)

---

## The rest of `math.h`, and complex numbers

### The idea

`math.h` is large: besides `sin` and `exp` there are `erf`, `tgamma` and `lgamma`, Bessel functions, `remquo`, `nexttoward`, and every function again for `float` (suffix `f`) and `long double` (suffix `l`). Writing them is specialist work (accuracy to within an **ulp**, a unit in the last place, over the whole range); every serious libc copies a few well-known implementations.

`complex.h` adds complex numbers (`double complex z = 1.0 + 2.0*I;`). The compiler does `+` and `-` inline, but for `*` and `/` it calls library functions (`__muldc3`, `__divdc3` and friends), because C's Annex G wants infinities and NaNs to behave sensibly, which the textbook formula does not do.

### An analogy

A school that teaches arithmetic but borrows its logarithm tables from a famous printer, and checks them against a second famous printer.

### How TheTaaJ does it

**Borrowed, and recorded.** The math functions are musl 1.2.5's, in `libc/c/libm`, with an `UPSTREAM` file listing every changed line. Entry 074 brought the first ones; entry 201 the rest (erf, gamma, Bessel, and 55 long double functions for the x87's 80-bit format), and math tests went from half passing to 96%. Float versions are built in `floats.c` from the double ones, rounded once more.

**Long double is two different types.** On x86_64 it is the x87's 80-bit format (64 mantissa bits); on AArch64 it is IEEE's 128-bit quad (113 bits), done in software. Entries 209 and 277 took it to the last bit:

- `strtold` of decimal text (entry 209) turns the digits into a big integer in 32-bit limbs, multiplies or divides by powers of ten, keeps a sticky bit for any non-zero remainder, and then reuses `round_hex` from the previous section. `printf("%Lf")` prints exact digits from the same unpacking `%a` uses. Before, both went through a double, and lost the last 11 (PC) or 60 (AArch64) bits.
- musl computes 16 of its long double functions in double precision for the 128-bit format (marked "TODO: broken implementation"). Entry 277 replaced them on AArch64 with FreeBSD's `ld128` code (and Arm's `tgamma128`), in `libc/c/libm/ld128`. The PC keeps musl's, which are right for 80 bits.

The ld128 test is a neat trick: on the PC, `gcc -mlong-double-128` makes `long double` the 128-bit format too, so the same files can be built on the host and compared against GCC's libquadmath, which has the same functions in the same format. It found two places where FreeBSD's code still carried 80-bit assumptions.

**Complex numbers** (entry 216) are musl's 68 files of `src/complex`, plus TheTaaJ's own multiply and divide helpers, because the Rust half's support library had only two of them:

`libc/c/complex_ops.c:1-23`
```c
/* complex_ops.c - what clang calls for `z * w` and `z / w` of complex
 * numbers when no instruction does it (J86, for complex.h):
 *
 *   __mulsc3 __muldc3   float and double multiplication, both CPUs
 *   __divsc3 __divdc3   float and double division, both CPUs
 *   __mulxc3 __divxc3   the x87's 80-bit long double, on the PC
 *   __multc3 __divtc3   IEEE's 128-bit long double, on AArch64
 *
 * The Rust half's support library has float's and double's
 * multiplication, and nothing else of these: until J86 a C program
 * dividing two complex numbers did not link. Its multiplication is here
 * too, so that the library does not keep the member of it that has them
 * (tools/thin-archive.py): that member has AArch64's quad multiplication
 * as well, which needs helpers the PC does not have, and the TCC test,
 * which links the Rust half whole, could not link it.
 *
 * Each is the C standard's own (C11 Annex G.5.1, _Cmultd and _Cdivd), as
 * compiler-rt and libgcc have them: the plain formula, and only when
 * both parts of it come out NaN, a second look for an infinity that the
 * formula turned into NaN - an infinite operand makes an infinite result,
 * and dividing by zero or by infinity does what C says. Division scales
 * the divisor by a power of two first, so its square neither overflows
 * nor underflows. One template, for each type. */
```

"One template" in C means a block of code written once with the type as a macro parameter, then included once per type. Entry 216 also found that AArch64's long double functions did not link at all from C (the support library's copies are hidden), and made AArch64 build the same musl list as the PC.

TCC has no complex numbers (C11 makes them optional), so `clib` checks them only when the compiler has them and otherwise says `clib: complex numbers not checked: this compiler has none`.

### Why this way

From entries 201, 209, 216 and 277:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Source of the math (201) | musl's C, recorded in `UPSTREAM` | Writing them: years of specialist work; musl's x87 assembly: C that is the same on both CPUs |
| Float functions | The double one, rounded once | musl's float files: more code; but `fmaf` is musl's own, because fma through double rounds twice |
| `strtold` (209) | Big integer, one rounding | Through double: wrong past 53 bits, and infinite past a double's range |
| AArch64 long double (277) | FreeBSD's ld128 for musl's 16 in double | Leaving musl's: right only to 16 digits of 34 |
| Testing ld128 | The host with `-mlong-double-128` against libquadmath | libc-test: its long double tables are for the x87's format only |
| Complex multiply/divide (216) | Annex G's algorithm, own file, checked against compiler-rt bit for bit | Linking compiler-rt's: its member drags in AArch64 quad helpers the TCC link cannot satisfy |

### See it work

From `make libc-test`:

- `strtold: N checks, all the same as the host's` (76052 in entry 209), and `format: N checks` including `%.0Lf` of the largest long double (4933 digits);
- `complex: N checks, all the same as compiler-rt's` (1371366 in entry 216);
- `make ld128-test`: `ld128: 17 functions within their bounds of libquadmath's (2 ulps, more for 4), and their special values`.

A C program on x86_64: `printf("%.25Lg\n", strtold("0.1", 0))` prints `0.1000000000000000000013553`. On TheTaaJ, `with files clib` includes `cexp(iπ) = -1` and `csqrt(-4) = 2i`.

### Read more

- [201 The rest of math.h](../docs/journal/201-math-rest.md)
- [209 Long doubles to the last bit](../docs/journal/209-long-double.md)
- [216 complex.h](../docs/journal/216-complex.md)
- [277 The rest of wordexp, and AArch64's long double to its last bits](../docs/journal/277-libc-1.md)

---

## The small missing pieces

### The idea

After the big parts, a C library is judged by its small ones: functions so old that every program assumes them. `strtok` (split a string at separators, keeping its place in a hidden static pointer; `strtok_r` takes the place as an argument and is safe with threads), `memmem`, `search.h`'s hash table and balanced tree, the old `random` and `drand48` generators, `strptime` (the reverse of `strftime`), and safe temporary files.

A **temporary file** must be created with a name nobody can guess and with `O_EXCL` (fail if it exists), or another program can create it first and read what you write. `tmpfile()` goes further: it removes the name at once, so the file exists only while it is open.

### An analogy

Moving into a new house and finding there is no bottle opener: nobody thought to list it, and everyone expects it.

### How TheTaaJ does it

Most are musl's, in `libc/c/musl` with an `UPSTREAM` file (entry 204). `strtok` did not exist at all until libc-test asked. Temporary files are TheTaaJ's own, with names from the kernel's random generator:

`libc/c/temp.c:77-90`
```c
/* A file nobody can name: made, then removed at once - it lives on while
 * it is open (the file service keeps a removed file for whoever has it). */
FILE *tmpfile(void)
{
    char name[] = "/tmp/tmpfile.XXXXXX";
    int fd = mkostemp(name, 0);
    if (fd < 0)
        return NULL;
    unlink(name);
    FILE *file = fdopen(fd, "w+");
    if (file == NULL)
        close(fd);
    return file;
}
```

That works only because, since entry 115, an open descriptor is a channel to the file and not its name (see "File descriptors" above).

Entry 204 is also a lesson in staying in one's lane: semaphores and barriers were written, made three more tests pass, and were taken out again, because the item list gave them to the scheduling lane.

### Why this way

From entry 204:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Source | musl's, with `UPSTREAM` | Writing them: no reason to differ, and musl's are tested |
| Temporary names | Six characters from the kernel's generator, `O_EXCL`, retry 100 times | A counter or the time: guessable |
| `mkstemp`'s parameter name | `pattern` | POSIX's `template`: a C++ keyword, and C++ includes the header |
| Semaphores | Left to the lane that owns them | Kept for three more passes: two people changing one thing |

### See it work

`make conformance64-test`: entry 204 took the rate from 59.7% to 63.5% (x86_64). `with files clib` checks `strtok`, `tmpfile` and the rest.

### Read more

- [204 The small missing pieces](../docs/journal/204-missing-small.md)

---

## Wide characters, UTF-8 and `scanf`

### The idea

C has two ways to hold text. **Multibyte** strings are `char` arrays in the locale's encoding (on TheTaaJ, UTF-8, where a character is 1 to 4 bytes). **Wide** strings are `wchar_t` arrays, one element per character. `mbrtowc` and `wcrtomb` convert one character at a time, and `wctype.h` classifies wide characters (`iswalpha`).

The **locale** decides which encoding a `char` string is in. C says every program starts in the "C" locale, where a byte is a character (`MB_CUR_MAX` is 1), and only `setlocale(LC_ALL, "")` switches to the user's locale.

`scanf` reads formatted input, the reverse of `printf`. Its subtle rule: a number conversion takes the **longest prefix that could start a number**, and then fails if that prefix is not a number. `sscanf("10e", "%lf", &d)` reads "10e" (because "10e5" would be a number), finds it is not one, and stores nothing.

### An analogy

Multibyte text is a sentence written in a script where some letters take several pen strokes; wide text is the same sentence with each letter on its own card. The locale says which script the strokes are in.

### How TheTaaJ does it

The conversions, classes and wide string functions are musl's; the locale switch is TheTaaJ's own, one flag for the whole program, `__taaj_utf8`, which musl's code reads:

`libc/c/locale.c:28-61`
```c
/* setlocale(part, name): "C" and "POSIX" are the one-byte locale; any
 * name of a UTF-8 one is TheTaaJ's UTF-8 locale, whatever language it
 * names (there are no languages: everything else stays "C"). "" asks the
 * environment - LC_ALL, the part's own variable, LANG - and with none
 * set, as musl does, is C.UTF-8. NULL only asks. Only LC_CTYPE changes
 * anything; the other parts accept the same names. */
char *setlocale(int part, const char *name)
{
    static char c[] = "C", utf8[] = "C.UTF-8";
    static const char *const variables[] = {"LC_CTYPE", "LC_NUMERIC", "LC_TIME", "LC_COLLATE", "LC_MONETARY", "LC_MESSAGES", "LC_CTYPE"};
    if (part < LC_CTYPE || part > LC_ALL)
        return NULL;
    if (name == NULL)
        return (part == LC_CTYPE || part == LC_ALL) && __taaj_utf8 ? utf8 : c;
    if (name[0] == '\0') {
        const char *from[] = {getenv("LC_ALL"), getenv(variables[part]), getenv("LANG")};
        name = utf8;
        for (int i = 0; i < 3; i++)
            if (from[i] != NULL && from[i][0] != '\0') {
                name = from[i];
                break;
            }
    }
    int to_utf8;
    if (strcmp(name, "C") == 0 || strcmp(name, "POSIX") == 0)
        to_utf8 = 0;
    else if (utf8_name(name))
        to_utf8 = 1;
    else
        return NULL;
    if (part == LC_CTYPE || part == LC_ALL)
        __taaj_utf8 = to_utf8;
    return to_utf8 ? utf8 : c;
}
```

The first attempt (entry 205) made all text UTF-8 from the start, and libc-test's `clocale_mbfuncs` said no: in "C" `MB_CUR_MAX` must be 1 and every byte must convert. So a program starts in "C", where byte 0xc3 becomes the code unit 0xdfc3 (musl's convention for a byte that is not a character), and becomes UTF-8 when it asks.

Wide `printf` (`swprintf` and family) came later, in entry 246, for C++.

`scanf` (entry 206) needed a new scanner. The old `sscanf` copied characters up to white space and let `strtod` say how many it used; that works on a string, where anything read too far is still there, but a stream can give back only one character. The new one reads from either, one character at a time, following each number's grammar:

`libc/c/scan.c:1-18`
```c
/* scan.c - sscanf: reading numbers and words out of a string, by a
 * format like printf's, the other way round.
 *
 *   sscanf("12 apples, 3.5 kg", "%d %s %lf", &n, word, &kg)
 *
 * sets n to 12, word to "apples," and kg to 3.5, and returns 3: how
 * many it set. It stops at the first thing that does not match, and
 * returns how many it had set by then - or EOF if the text ran out
 * before the first.
 *
 * What the format can say:
 *
 *   a space        any amount of white space in the text, even none
 *   a character    that character
 *   %%             a %
 *   %d %i %u %o %x integers: ten, as C reads them (0x..., 0...), ten
 *                  unsigned, eight, sixteen
 *   %f %e %g %a    a floating-point number, as strtod reads it
```

### Why this way

From entries 205 and 206:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Start-up locale (205) | "C", one byte a character | Always UTF-8: wrong by the C standard, and libc-test said so |
| Which locales | "C" and any UTF-8 name; other languages refused | Real languages: no data for them, and refusing is honest |
| Locale scope | One flag for the program | Per-thread locales (`uselocale`): left undone |
| `wcstol` and kin | Leading ASCII to the narrow function | musl's: built on its stdio's insides, which TheTaaJ's stdio does not have |
| Scanner (206) | One character at a time, by grammar, with one put back | Copy-then-`strtod`: cannot work on a stream and accepts "10e" |

### See it work

- `make libc-test`: `scan: N checks, all the same as the host's sscanf` (200461 in entry 206).
- A C program with `setlocale(LC_ALL, "")` then `mbrtowc` on "é": 2 bytes read, the character 0xe9; without `setlocale`, 1 byte, the code unit 0xdfc3.
- `sscanf("10e", "%lf", &d)` returns 0.

### Read more

- [205 Wide characters and a UTF-8 locale](../docs/journal/205-wide-utf8.md)
- [206 scanf from streams](../docs/journal/206-fscanf.md)

---

## Headers for ports: regex, iconv, C11 threads, nftw, syslog, ioctl

### The idea

Ported programs pull in headers a hand-written program rarely needs. `regex.h` (POSIX regular expressions: grep, sed, awk, every search box), `iconv.h` (convert between encodings), `threads.h` (C11's own thread API, a thinner cousin of pthreads), `ftw.h` (walk a directory tree), `syslog.h` (write to the system log), `sys/ioctl.h` (device-specific requests: a terminal's size, non-blocking mode). A missing header means the port does not compile, so each one is worth more than its size.

### An analogy

Adapters in a travel bag: each is small, but without the right one a whole appliance is useless.

### How TheTaaJ does it

**regex and iconv** (entry 212) are musl's: the TRE engine for regex, matching on wide characters, so UTF-8 patterns match by character once the locale is UTF-8. iconv knows UTF-8/16/32, Latin and Windows code pages, and the big Asian encodings; its tables are about 400 KiB of source, linked only into programs that call `iconv_open`. One change to musl: its iconv switched the thread's locale to UTF-8 while converting, which here would change the one locale under every thread, so iconv calls private UTF-8-only copies of `mbrtowc` and `wcrtomb` instead.

**C11 threads** (entry 215) are a few lines each over the pthread calls, so the two can be mixed. `mtx_timedlock` had no `pthread_mutex_timedlock` to stand on, and polls instead:

`libc/c/threads.c:125-140`
```c
int mtx_timedlock(mtx_t *__restrict mutex, const struct timespec *__restrict deadline)
{
    for (;;) {
        int answer = mtx_trylock(mutex);
        if (answer != thrd_busy)
            return answer;
        struct timespec now;
        if (timespec_get(&now, TIME_UTC) != TIME_UTC)
            return thrd_error;
        if (later(&now, deadline))
            return thrd_timedout;
        long long rest = (long long)(deadline->tv_sec - now.tv_sec) * 1000000000LL + (deadline->tv_nsec - now.tv_nsec);
        struct timespec nap = {0, rest < 1000000 ? (long)rest : 1000000};
        nanosleep(&nap, NULL);
    }
}
```

Correct, but it may wait up to a millisecond longer than it must; the journal says so.

**nftw and ftw** are musl's, with `ftw` rewritten: musl called the program's three-argument function through a four-argument pointer, which C leaves undefined.

**syslog** is TheTaaJ's own: each line is one write to the kernel's debug log, which the log service keeps in `/var/log/system.log`. The line is `[ident:pid] message`, and the level is written as a word the log service reads (`error: ...`, `warning: ...`).

**ioctl** does only what has a meaning here:

`libc/c/ioctl.c:1-5`
```c
/* ioctl.c - ioctl (sys/ioctl.h, J86): the requests that are only
 * another way to say what fcntl does, the terminal's that termios.c
 * does (J85) - its mode, TCGETS and TCSETS*, and its size, TIOCGWINSZ -
 * and ENOTTY for the rest: no descriptor is any other device with
 * requests of its own. */
```

In entry 215, terminal requests failed with `ENOTTY` too; the terminal work since (J85) added the termios and window-size requests.

### Why this way

From entries 212 and 215:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| regex, iconv | musl's | Writing them: large, subtle, and musl's pass musl's suite |
| iconv and the locale | Private UTF-8 copies of two functions | Switching the locale: one locale for all threads; a thread-local flag: tcc's AArch64 linker cannot place a thread-local |
| C11 threads | Thin wrappers over pthreads | A second implementation: two sets of bugs, and they could not be mixed |
| syslog | One write per line to the kernel log | A socket to a daemon: TheTaaJ's log service already reads the kernel log |
| ioctl | Only requests with a meaning; `ENOTTY` otherwise | Pretending: a program would believe a device was there |

Two back-reference regex cases still fail (TRE's matcher as musl ships it), and that is recorded rather than patched.

### See it work

On TheTaaJ, `with files clib` (in `boot64-test`) runs the regex, thread, nftw, ioctl and syslog checks; afterwards the system log holds `[clib:N] error: syslog says: no such file or directory`. A C program: `regcomp(&re, "([a-z]+)-([0-9]+)", REG_EXTENDED)` then `regexec` on `"id: abc-123."` matches from 4 to 11.

### Read more

- [212 Regular expressions and iconv](../docs/journal/212-regex-iconv.md)
- [215 C11 threads, nftw, syslog and ioctl](../docs/journal/215-more-headers.md)

---

## `wordexp`: the shell's words from C

### The idea

`wordexp(words, &we, flags)` expands a string exactly as the shell would expand a command's arguments: variables, `~`, `$((...))`, command substitution, field splitting, wildcards. It is how a program reads a configuration line like `editor = $HOME/bin/ed -n` the way a user expects. Flags refuse dangerous input: `WRDE_NOCMD` forbids command substitution, and characters like `|` or `;` give `WRDE_BADCHAR`.

### An analogy

Handing a sentence to the shell's own interpreter and asking only for the list of words, not for anything to be done.

### How TheTaaJ does it

glibc and musl start a shell process for every call. TheTaaJ's libc contains a shell (`libc/src/sh.rs`, the one `sh -c` and `system` use; chapter 11), so `wordexp` calls its expansion directly, after a check of the words:

`libc/src/sh_system.rs:1019-1039`
```rust
pub unsafe extern "C" fn wordexp(words: *const c_char, result: *mut WordExp, flags: c_int) -> c_int {
    // SAFETY: the caller's promise.
    let text = unsafe { CStr::from_ptr(words) }.to_string_lossy().into_owned();
    match crate::sh::wordexp_check(&text, flags & WRDE_NOCMD != 0) {
        Ok(()) => {}
        Err(crate::sh::Unwordable::BadCharacter) => return WRDE_BADCHAR,
        Err(crate::sh::Unwordable::CommandSubstitution) => return WRDE_CMDSUB,
        Err(crate::sh::Unwordable::Syntax) => return WRDE_SYNTAX,
    }
    let mut environment = Vec::new();
    // SAFETY: environ is always an array of strings, ending in null.
    unsafe {
        let mut at = environ;
        while let Some(entry) = at.read().as_ref() {
            environment.push(CStr::from_ptr(entry).to_string_lossy().into_owned());
            at = at.add(1);
        }
    }
    // A command substitution runs sh, found as system() finds it - not
    // this program, which is not a shell.
    let system = TheTaaJ::new(String::from("sh"), false);
```

`CStr::from_ptr` wraps a C string (a pointer to bytes ending in zero) so Rust can read it; `to_string_lossy` turns it into Rust text, replacing invalid UTF-8. The `while let Some(entry) = at.read().as_ref()` loop walks the C array `environ` until its null pointer: `as_ref()` on a raw pointer gives `None` for null.

Only a command substitution starts a process. libc-test's `functional/wordexp` found gaps in the shell language itself (quotes inside `${X-word}`, `${X?word}`, a built-in `printf`, `$'...'` quoting), which entry 277 fixed in the shell, so scripts gained too; the test now passes on both CPUs.

### Why this way

From entries 217 and 277:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How to expand | libc's own shell, in process | Starting `sh` per call: slower, and the shell is already in the library |
| Dangerous characters | A check before any expansion | Expanding and then looking: a command could already have run |
| Shell gaps found by the test | Fixed in the shell (entry 277) | Special cases in `wordexp`: scripts would still have the bugs |

### See it work

- `make libc-test` runs the shell's host tests (`rustc --test libc/src/sh.rs`), including `wordexp_check` accepting `$(ls | wc)` and refusing `a|b`.
- `with programs clib` on TheTaaJ: wordexp checks (a variable split, quotes kept, `~`, arithmetic).
- `make conformance64-test`: `functional/wordexp` passes.

### Read more

- [217 wordexp](../docs/journal/217-wordexp.md)
- [277 The rest of wordexp, and AArch64's long double to its last bits](../docs/journal/277-libc-1.md)

---

## Time zones

### The idea

`time()` gives seconds since 1970 in UTC. `localtime` turns that into a calendar date in the user's **time zone**, which is set by the `TZ` environment variable in one of two forms:

- a **POSIX string**, describing the rule directly: `EST5EDT,M3.2.0,M11.1.0` is "standard time EST, 5 hours *west* of UTC; daylight time EDT; it starts on the 2nd Sunday of March and ends on the 1st Sunday of November";
- the name of a **zone file** from the tz database (`Asia/Kolkata`), in the binary TZif format (RFC 8536): every change of offset in the zone's history, plus a POSIX string for the future.

`mktime` goes the other way, and has two awkward hours a year: one that never happens (clocks jump forward) and one that happens twice.

### An analogy

A timetable that says "trains leave at 9:00 local time", and a booklet listing, for each town, when it changed its clocks in the last hundred years.

### How TheTaaJ does it

`libc/c/time.c` reads both forms. The comment at the top of the time zone part is the best short guide to POSIX strings:

`libc/c/time.c:82-98`
```c
/* ---- the time zone (J103) ----
 *
 * TZ, as POSIX says it is written: a standard time's name and how far
 * WEST of UTC it is, then - if there is one - daylight saving time's
 * name, its offset (an hour less, if not given), and when it starts and
 * ends each year:
 *
 *   IST-5:30                     India: 5 h 30 min east, all year
 *   EST5EDT,M3.2.0,M11.1.0       New York: from the 2nd Sunday of March
 *                                to the 1st Sunday of November, at 2:00
 *   <+0330>-3:30                 a name in <>, digits and signs allowed
 *   AEST-10AEDT,M10.1.0,M4.1.0/3 Sydney: summer across the new year
 *
 * A day is Mm.w.d (month, week 1-5 - 5 the last - and weekday, Sunday
 * 0), Jn (1-365, 29 February never counted) or n (0-365, counted); each
 * with /time, local, 2:00 if not said. Daylight saving time with no
 * rules has America's (M3.2.0,M11.1.0), as glibc gives it.
```

Zone files are looked up in `/share/zoneinfo`, and **read whole and checked before any of it is used**: counts within the file and within limits, every index pointing inside, times in order, offsets within 26 hours. A file that fails any check is treated as UTC. Transitions are found by binary search; after the last one, the file's footer (a POSIX string) is read by the first part's parser. `mktime` uses one algorithm for both forms: try the local time with each offset in force a day either side, and keep the readings whose instant really has that offset.

`struct tm` kept its layout (no `tm_gmtoff`), because libc++ and the LLVM port were built against it and a longer struct would have `localtime_r` write past their copies.

The boot disks carry a few zones copied from the host's `/usr/share/zoneinfo` (`tools/put-zoneinfo.sh`); the run disks carry 58.

### Why this way

From entries 218 and 219:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| No `TZ` | UTC, as before | A default zone: nothing to base it on, and old programs would change |
| `struct tm` | Unchanged; `%z` and `%Z` recompute | Adding `tm_gmtoff`: libc++ and LLVM built with the old size |
| Zone files | Read whole, checked, then used | Trusting the file: a damaged one would read past its end |
| Testing | Against glibc, over each zone's history 1902-2096 | Hand-picked dates: the hard zones (Lord Howe, Casablanca, Apia) would be missed |
| Where glibc is not POSIX | Written down in the test, POSIX followed | Copying glibc: e.g. glibc applies no rules before 1970 for POSIX strings |

### See it work

- `make libc-test`: `time: 2640843 checks of 15 time zones and 28 zone files, all the same as the host's` (entry 219's count). Damaged copies of two zone files are also read 400 ways under AddressSanitizer.
- `with programs clib` on TheTaaJ: `IST-5:30` at the epoch is 05:30 with `%z %Z` = `+0530 IST`; `Asia/Kolkata` in summer 1944 has daylight time; a zone with no file is UTC.

### Read more

- [218 Time zones: TZ as POSIX writes it](../docs/journal/218-time-zones.md)
- [219 Zone files](../docs/journal/219-zone-files.md)

---

## The stack protector and stack probes

### The idea

Two classic C stack bugs. A **buffer overflow** writes past an array on the stack and over the function's return address, so `return` jumps wherever the attacker's bytes say. The **stack protector** places a secret value (the **canary**, or guard) between the locals and the return address on entry, and checks it before returning; an overflow must pass through it.

A **stack clash** is subtler: a function with a frame bigger than a page moves the stack pointer down past the **guard page** (the unmapped page below the stack that should catch runaway stacks) in one step, and its first write lands in whatever memory lies below. **Stack probes** touch each page on the way down, so the guard page is always hit first.

### An analogy

A thread tied across a doorway: if it is broken when you come back, someone has been through. Probes are testing each stair before stepping, instead of jumping down a flight.

### How TheTaaJ does it

Before entry 211, C programs were built with `-fno-stack-protector` and no probes (Rust checks bounds and probes on its own). Now `TAAJ_STACK_FLAGS` adds `-fstack-protector-strong` and `-Xclang -fstack-clash-protection` to every C and C++ program and to libc's own C. (The clang driver drops `-fstack-clash-protection` for targets it does not know, with a warning nobody sees; `-Xclang` passes it straight to the compiler proper, where it works.) The library supplies the two names the compiler uses:

`libc/src/stack.rs:23-36`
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
```

`& !0xff` clears the lowest byte: in Rust `!` on an integer flips every bit, so `!0xff` is all ones except the bottom eight. A string copy that runs past its room stops at a zero byte, so it cannot write the guard back unchanged. `AtomicUsize` is used because a `static` in Rust may not be changed through a plain write; an atomic has the same layout as a `usize`, which is what C code reads.

`libc/src/stack.rs:43-54`
```rust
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

`-> !` is Rust's "never returns" type. The message is written with `write`, not `fprintf`, because the program's state is already suspect.

### Why this way

From entry 211:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which protector | `-strong`: functions with arrays or address-taken locals | `-all`: costs in every function; plain: misses small arrays |
| Where the guard lives | One global (clang's choice for an unknown OS) | A per-thread word at the thread pointer: needs `-mstack-protector-guard=tls` and room in the thread block |
| When it is made | First thing in `_start` | Later: a C function running across the change would fail on return |
| Low byte | Zero | Fully random: a string overflow could rewrite it exactly |
| Probes | `-Xclang -fstack-clash-protection` | The driver flag: silently dropped for this target |
| libc++ and LLVM | Left without, for now | Changing `TAAJ_CXX_BASE`: rebuilds both, a night's work of its own |

### See it work

- On TheTaaJ, `clib smash` writes 48 bytes into 16: `stack protector: a function's stack frame was overwritten (stack smashing)`, then `clib was ended by signal 6 (SIGABRT)` (typed by `boot64-test` and `aarch64-keys-test`).
- `make libc-test` compiles a function with a 100 000-byte frame for each CPU and checks that the guard is read and the frame is entered a page at a time.
- `make bigmem64-test`: deep stacks of 64 KiB frames, and a thread that runs off its stack is still ended.

### Read more

- [211 The stack protector and stack probes in C programs](../docs/journal/211-stack-protector.md)

---

## What C++ needed: `<filesystem>`, `random_device`, wide streams

### The idea

C++'s standard library (libc++ here; chapter 13) is built on the C library. Three of its parts were switched off when C++ arrived (entry 072) because the C library had nothing under them: directories, a source of entropy, and wide characters. Once the C library had them, turning the parts on mostly meant finding the few C functions libc++ still asked for.

### An analogy

A second storey that could only be built once the ground floor had stairs.

### How TheTaaJ does it

Entry 246 turned on `<filesystem>`, `std::random_device` and wide characters in libc++'s configuration (`ports/llvm/taaj/__config_site`). `std::random_device` draws from `arc4random`, as on the BSDs, rather than opening `/dev/urandom`. libc++ then asked the C library for: `wcscoll` and `wcsxfrm` (in the C locale, `wcscmp`'s order), the wide `printf` family (`swprintf` and kin, walking the format one conversion at a time and printing numbers with `snprintf`, whose output is ASCII), `%lc` and `%ls` in `printf`, `fseeko`/`ftello`, and `pathconf`. The C++ time zones (`std::chrono::zoned_time`) stay off: libc++ wants a database of its own.

The test program `cxxfs` is standard C++ only, and the same source built for the host with libstdc++ passes the same 35 checks: the checks are themselves checked.

### Why this way

From entry 246:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| `random_device`'s source | `arc4random` | A file `/dev/urandom`: TheTaaJ's randomness is a kernel call, not a device file |
| Wide printf | Format walked per conversion, numbers by `snprintf` | A second full printf engine for `wchar_t` |
| C++ time zones | Off | libc++'s own tz database: a second copy of what `time.c` reads |
| Proof | A program checked against the host's libstdc++ too | Checks run only on TheTaaJ: a wrong expectation would pass |

### See it work

`make cxx64-test` and `make aarch64-cxx-test` type `with files cxxfs`, expecting `c++ files: 35 checks, all passed`. In entry 246, the libc-test rate also rose (71.4% on x86_64), because the new C functions were ones the suite tests too.

### Read more

- [246 C++: filesystem, random_device and wide characters](../docs/journal/246-cxx-files.md)
- Chapter [13-toolchains-and-self-hosting](13-toolchains-and-self-hosting.md), for libc++ itself.

---

## Keeping the map up to date

### The idea

A library this size needs a map: which file holds what, and which parts are tested on the host. Maps go stale silently, because nothing fails when a comment is wrong.

### An analogy

The floor plan by the lift: useful only if someone updates it when walls move.

### How TheTaaJ does it

There are two maps. The overview at the top of `libc/src/lib.rs` has a table for each half of the library, one line per file, and which files are tested alone on the host. Entry 191 found it badly out of date (it still described one-thread pthreads and an `emutls.c` that no longer existed, and said exec and wait "say they cannot"), and rewrote it, checking each line against the file's own opening comment and exports. Three of its own first claims were wrong and fixed before merging: for example, `errno` is a field of each thread's record, not a thread-local variable.

`docs/c-programs.md` is the recipe page for writing and building a C program for TheTaaJ (the short way `make cput C=name`, the long way with three commands, and a "what you see, what it means" table). Its header table and its list of what the library "does not have" are kept in step with this chapter: threads, `scanf` from a stream, `termios`, wide characters and all of `math.h` are there, and the compiler flags it gives are the Makefile's `TAAJ_CFLAGS`.

### Why this way

From entry 191:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Form of the overview | Two tables, one line per file | Paragraphs added over time: what made it stale |
| Checking it | Each line against the file it describes | From memory: three wrong claims in the first draft |

### See it work

Read the top of `libc/src/lib.rs`. `make libc-test` still passes: entry 191 changed only comments.

### Read more

- [191 libc's overview brought up to date](../docs/journal/191-libc-overview.md)

---

## Summary

- TheTaaJ's C library is a Rust core (start-up, descriptors, memory, processes, threads) with a C half on top (stdio, formatting, math, most of the headers), built as one `libc.a` with `extern "C"` and `#[no_mangle]` joining the halves.
- `_start` is an ordinary Rust function: it reads what the program was handed, makes the stack guard, runs constructors, calls `main`, and `exit` flushes the streams; `_exit` does not.
- The descriptor table lives in the program, because the kernel knows nothing about files. Since entry 115 an open file is a channel to the file service, so rename and remove behave as on Unix.
- stdio is C over seven calls, testable on the host by renaming symbols in the object file. Unbuffered is a one-byte buffer; `stderr` borrows a stack buffer per `fprintf` so a line is one write.
- `malloc` uses size classes in 64 KiB pieces with per-thread caches, and can catch double frees and overruns.
- Programs start programs through init (`posix_spawn`); `exec` is spawn, wait and exit with the child's code; descriptors without close-on-exec travel to the child over one startup channel. Pipes are channels; `poll` lives in libc because only libc knows both halves of a pipe's state.
- Randomness comes from the kernel's ChaCha20 generator; `arc4random_uniform` removes modulo bias.
- libc-test measures the library against the standard and may only go up: from 12.9% to about 72% over thirty entries, mostly by adding `fenv.h`, hex floats, correct math flags, musl's math and complex functions, wide characters, `scanf`, regex, iconv and more.
- Floating point is held to the last bit: correct rounding with a sticky bit, `-ffp-exception-behavior=strict` to keep flags, long double exact on both its formats (x87 80-bit, IEEE 128-bit, the latter from FreeBSD's ld128 code).
- Borrowed code (musl, FreeBSD, Arm) is recorded in `UPSTREAM` files, and every borrowed or own piece is checked against a reference: glibc, compiler-rt, libquadmath, or the host's libstdc++.
- The stack protector and stack probes are on for C; time zones read POSIX strings and validated zone files; `wordexp` uses the library's own shell.

## Glossary

- **ABI**: the rules for how compiled code calls functions and lays out data on a CPU (argument registers, type sizes, `char`'s sign).
- **Baseline**: the stored libc-test results a new run is compared with; a lost pass fails the test.
- **Buffering mode**: when a stream sends text (full buffer, each line, or at once).
- **Canary / guard**: the secret value the stack protector places in a frame and checks before returning.
- **Close-on-exec**: a descriptor flag meaning "do not give this to a program I start".
- **Constant folding**: a compiler computing a result at compile time, which can lose floating-point flags.
- **crt0 / `_start`**: the code that runs before `main`.
- **Descriptor**: a small number standing for an open file, pipe or socket.
- **Differential testing**: running two implementations on the same input and comparing outputs.
- **Exception flags**: sticky floating-point status bits (inexact, underflow, overflow, divide-by-zero, invalid).
- **File action**: a step (`open`, `dup2`, `close`) `posix_spawn` performs on the child's descriptors before it starts.
- **Hex float**: a floating-point number written in hexadecimal with a binary exponent, `0x1.8p3`.
- **Locale**: the setting that decides, among other things, which encoding a `char` string is in.
- **Long double**: C's widest floating type: 80-bit x87 on x86_64, 128-bit IEEE on AArch64 here.
- **Open file description**: the shared object behind `dup`ed descriptors, holding the offset.
- **Rejection sampling**: discarding random values that would bias a result.
- **Rounding mode**: which neighbour an inexact floating-point result is rounded to.
- **Short read**: a `read` that returns fewer bytes than asked.
- **Stack clash / probes**: a large frame skipping the guard page; touching each page to prevent it.
- **Sticky bit**: one bit recording whether any discarded digit was non-zero, enough for correct rounding.
- **Stream (`FILE`)**: a buffer in front of a descriptor.
- **Subnormal**: a number below the normal range, with fewer bits of precision.
- **TZif**: the binary zone file format of the tz database (RFC 8536).
- **ulp**: unit in the last place; the measure of a math function's error.
- **Wide character**: a `wchar_t`, one array element per character.
