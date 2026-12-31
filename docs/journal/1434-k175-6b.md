# K175, k175-6b: libc's Rust half builds for i686 - the thread pointer through GS, the ILP32 layouts per width, libc.a for i686

*Journal entry · TheJat-WSL, 2026-12-25. On k175-5 (entry NNN-k175-5a), k175-6a merged in. TheTaaJ only: libc/src (threads, statvfs, system, status, poll, timers, sched, stack, font_files, lib), libc/include (sys/time.h, sys/statvfs.h), libc/.cargo/config.toml, tools/crypto-c.sh, Makefile. The kernel is k175-5's, unchanged; abi unchanged. Built and host-tested; nothing to boot.*

## Why

k175-6a left libc's Rust half (taaj-libc) not building for i686: `cargo check` for i686 stopped at 16 errors. Until it builds there is no libc.a for i686, so no C program can be linked. The C half's objects also need `__divdi3` and its kin, which only the Rust half's compiler-builtins gives.

The errors were in four groups:
- the thread pointer and TLS block (threads.rs), with no x86 case: k175-5's GS convention;
- statvfs's `c_ulong` fields filled from u64;
- three layout assertions written for LP64 (`Condition`, `Attributes`, `TaajGlyph`);
- with them, not an error but wrong: the times written as `c_long` where k175-6a made time_t 64-bit.

## What was done

**Step 0.** `git merge origin/k175-6a`. One conflict, the Makefile's comment above `check-i686`: k175-6a's text kept, with k175-5a's line "the 32-bit kernel itself is kernel-i686, below". The kernel stays at k175-5's (fb045bd); k175-6a had not changed it. `make check-i686` passed after the merge.

**Building it.** libc64 builds the Rust half with `cargo build --release` in libc/, for the target in libc/.cargo/config.toml (targets/x86_64-unknown-none-hardfloat.json, build-std core and alloc). The i686 build is the same for `targets/i686-unknown-none-hardfloat.json`, the target user's programs are already checked for:
- libc/.cargo/config.toml, `[target.i686-unknown-none-hardfloat]`:
  - rustflags: `relocation-model=pie`, as x86_64's, and `-L native=build/crypto-c/i686`.
  - The compiler_builtins override (`.compiler-rt`), read from its build script's run/stdout for i686. It gives the same lines as x86_64's.
- tools/crypto-c.sh: an `i686` kind, `--target=i686-unknown-none-elf -march=pentium4 -mfpmath=sse`, the programs' CPU and libc's C flags. crypto (feature "audited") links libtaaj_audited.a, so without it the build stopped at "could not find native static library `taaj_audited`". It compiles with the same one warning as the other freestanding kinds: HACL*'s Lib_Memzero0.c `#warning`.
- `make check-i686` now also:
  - depends on build/crypto-c/i686/libtaaj_audited.a;
  - builds libc's Rust half for i686 (release, as libc64), into build/i686-check;
  - puts it together with the 306 C objects as libc64 does (strip-debug, `LIBC_RUST_PRIVATE`, `ar rs`, thin-archive.py): build/i686-check/c/libc.a.

It takes about 30 seconds from a warm cache.

**The thread pointer: GS on i686.** i386's TLS is variant II, as x86_64's:
- The block ends where the TCB starts.
- The linker puts every variable at a negative offset from the thread pointer.
- The ABI asks for the thread pointer's own value at `%gs:0`.

So i686 takes x86_64's path everywhere, with GS for FS:
- `area_layout`, `reserve_range` and `add_late_parts` take `any(x86_64, x86)`.
- `tls_area` writes the TCB as on x86_64: word 0 is its own address, word 1 the record's.
- `thread_pointer()` is `mov {}, gs:0`.
- `current()` is `mov {}, gs:4`: the TCB's second word, the record.
- `TCB` is two words: `2 * size_of::<usize>()`. That is 16 on the 64-bit CPUs, as before, and 8 on i686.

The disassembly of libc.a for i686 shows `movl %gs:0x4, %eax` where errno and the rest find the record.

**The program headers per width.** Found by reading, with no error to show it. `read_template` (PT_TLS) and `main_stack` (PT_GNU_STACK) read PROGRAM_HEADERS' copy as ELF64: 56-byte entries, 8-byte words. On i686 the kernel copies the file's own headers (k175-3): ELF32's 32 bytes, 4-byte words, and `p_flags` after `p_memsz`. So i686's template would have been read from the wrong places.
- `PHENT` is 56, or 32 where pointers are 32 bits.
- `header_fields(h)` gives (p_type, p_vaddr, p_filesz, p_memsz, p_align) from either layout: ELF32's at 0, 8, 16, 20 and 28.

Both readers use it.

**statvfs.** sys/statvfs.h's `fsblkcnt_t` and `fsfilcnt_t` were `unsigned long`. On ILP32 that is 32 bits: a volume of more than 2^32 blocks, or blocks counted past that, would be cut.
- They are now `unsigned long long` on ILP32, 64 bits as `blkcnt_t` (k175-6a) and as SPACE's counts. On LP64 they are `unsigned long` as before.
- The Rust half's six count fields are `FsCount` (u64). That is `c_ulong` on the 64-bit machines, so their struct is unchanged.
- `f_bsize`, `f_frsize`, `f_flag`, `f_namemax` and `f_fsid` stay `unsigned long`: 32 bits on i686, filled from the u32 fields as before.
- `f_fsid` is the volume id's first `sizeof(unsigned long)` bytes: eight as before, four on i686.

**The size assertions, per width.** Each one now gives both widths' numbers, and the offsets that tell a wrong layout from a right size. Each number is clang's for the C header on that target (below):
- `Condition` (pthread_cond_t: two ints and a pointer): 16, the mutex at 8, on 64 bits; 12, the mutex at 8, on i686.
- `Attributes` (pthread_attr_t: two ints, two unsigned longs and a pointer, two ints, two longs): 56 on 64 bits; 36 on i686, glibc's i386 size too. Also `stack_size`, `guard_size`, `policy` and `_spare` at 8, 24, 32 and 40, or 8, 16, 20 and 28.
- `TaajGlyph` (struct taaj_glyph: five 32-bit fields and a pointer): 32, the pointer at 24; 24, the pointer at 20.
- New, for the types changed here:
  - `Stat`: 120 or 104, the fields at 24, 40, 48, 72 and 88, or 24, 36, 44, 68 and 80. A 64-bit field is 4-aligned in an i386 structure, so the 64-bit hole after `st_gid` is not there.
  - `Timespec` and `Timeval`: 16, or 12 with tv_nsec at 8.
  - `Rusage`: 144 or 80.
  - `Statvfs`: 88, or 68, with `f_blocks` at 16 or 8 and `f_fsid` at 64 or 56.

They are `const` assertions, so they hold in every build for that width: libc64 checks the 64-bit numbers, `check-i686` the i686 ones. status.rs's `#[cfg(test)]` layout test is never run (libc's host tests are files that compile without `taaj`). Its 64-bit numbers are now these compile-time ones.

The C side, measured with clang for `i686-unknown-none-elf` and `x86_64-unknown-none-elf` against libc/include (sizeof and offsetof):

| | x86_64 | i686 |
|---|---|---|
| struct stat (size; st_mode, st_rdev, st_size, st_atim, st_mtim) | 120; 24, 40, 48, 72, 88 | 104; 24, 36, 44, 68, 80 |
| struct timespec, struct timeval | 16, 16 | 12, 12 |
| struct statvfs (size; f_blocks, f_fsid) | 88; 16, 64 | 68; 8, 56 |
| struct rusage | 144 | 80 |
| pthread_cond_t, pthread_attr_t | 16, 56 | 12, 36 |
| taaj_glyph (size; coverage) | 32; 24 | 24; 20 |

**The times, 64-bit time_t.** `system::TimeT` is i64: time.h's time_t, `long` on the 64-bit machines and `long long` on i686.
- `Timespec { tv_sec: TimeT, tv_nsec: c_long }`, in system.rs. threads.rs's own copy, used by sem_timedwait and pthread's timed waits, takes TimeT too.
- `status::Time` (stat's st_atim and the rest, and utimensat's times): seconds as TimeT. `time_of` saturates at TimeT::MAX.
- `time()` takes and returns a time_t.
- `utime` reads struct utimbuf's two time_t. It read two `c_long`, which on i686 would be the first time_t's halves.
- `utimes` reads two `Timeval`s. It read four `c_long`.
- `struct timeval`: sys/time.h's `tv_sec` was `long`. It is now `time_t`: 64 bits on i686, as k175-6a made time_t; the long it always was on the 64-bit machines. `tv_usec` stays a long. The Rust half's three copies take TimeT: system.rs's `Timeval`, poll.rs's `TimeVal` (select) and `Rusage`'s two times, now `Timeval`s and not `[c_long; 2]`.
- select's timeout in milliseconds is an i64 (`deadline`). It was a `c_long`, which on i686 would have wrapped a timeout over 24 days.
- nanosleep, usleep, sched_rr_get_interval, clock_nanosleep and the itimers write and read the same fields through these types.

`clock_t` and struct tms stay `long`, as the header says (k175-6a: it wraps after 35 minutes of processor time on i686, as on Linux's i386).

**What building found next.** Once those errors were fixed, the lint pass found one more:
- stack.rs: `__stack_chk_guard`'s fixed value `0x595e_9fbd_94fd_a700` does not fit a 32-bit usize. It is now written `_u64 as usize`: on i686 its low 32 bits, whose low byte is still 0.

Read for i686 while there:
- lib.rs had no `_start` for i686, so no C program could link. It has one now, and `ENTRY_GAP` is 20 on i686 (the convention below).
- `uname -m` said "x86_64" on any CPU but AArch64 and RISC-V. It says "i686" on i686.

### The contract for the kernel (k175-5b)

libc on i686 relies on what follows. abi needs no new constant: the numbers are THREAD_POINTER's and THREAD_CREATE's, and the selector is the kernel's own business (libc never loads GS).

**The thread pointer is GS's base.**
1. **The descriptor.** It is a ring-3 data segment:
   - DPL 3, present, writable, 32-bit (D/B = 1);
   - limit 0xFFFFF with 4 KiB granularity: 4 GiB, so that variant II's negative offsets (`%gs:-N`, offset 2^32 - N) wrap to base - N;
   - base = the running thread's thread pointer (32 bits).

   It sits at the same index in every CPU's GDT, so the selector in GS stays good when a thread moves to another CPU.
2. **GS.** It holds that selector (RPL 3) whenever a thread runs in ring 3, from its first instruction, a new process's first thread too (base 0 until it sets one). It must not be a null selector. Then libc's first `%gs:4` reads linear address 4 and faults as an access to page 0 does, as x86_64's `fs:8` with FS base 0 does, not as a #GP.
3. **A switch.** On every switch to a thread the kernel writes that thread's pointer into the CPU's entry and reloads GS: the CPU keeps the base it loaded until GS is loaded again. Every return to ring 3 (`int 0x80`, an interrupt, a fault handled, signal delivery and `signal_return`) leaves GS as the thread had it. The kernel's own code does not use GS (`gs` on i686, k175-6a).
4. **THREAD_POINTER (28).** `thread_pointer(value)`: argument block word 0 is the new base, as a u64.
   - A value at or above USER_END (0x8000_0000 on i686, k175-4) is BadAddress, as THREAD_CREATE checks its pointer; the high 32 bits are then zero.
   - It takes effect before the call returns to ring 3: the entry rewritten, GS reloaded.
   - It returns 0. libc calls it once, in `threads::init`, for the main thread.
5. **THREAD_CREATE (26).** `thread_create(entry, stack, argument, pointer)`: `pointer`, word 3, is the new thread's GS base from its first instruction. libc gives every thread it makes its own there (`pthread_create`).
6. **What %gs:0 holds.** libc writes it; the kernel neither reads nor writes the TCB.
   - `[base + 0]` is `base` itself, i386's ABI: `movl %gs:0, %eax` gives the thread pointer.
   - `[base + 4]` is the thread's record in libc.
   - The TLS block lies just below `base`. libc's late libraries' reserve is below the block.

**Entering a program and a thread.** i386's convention passes arguments on the stack. So the kernel enters `_start` and a new thread's `entry` as if they had been called with two u64 arguments:
- at the stack top S (16-aligned), esp = S - 20;
- `[esp]` = 0, the return address;
- `[esp+4]` = the first argument, a u64: the startup handles, or THREAD_CREATE's `argument`;
- `[esp+12]` = the second, a u64: the parent's argument, or 0 for a thread.

Then esp + 4 is 16-aligned at the first instruction, as the i386 psABI asks of a function's entry. That makes the kernel's i686 `syscall::ENTRY_STACK_GAP` 20, which libc's `ENTRY_GAP` matches. k175-5a set it to 32, with a comment about the kernel stack's interrupt frame. In process.rs it is the user stack's gap, so k175-5b is to make it 20. libc's `begin` (pthread's thread entry) and taaj's `program!` `_start` are ordinary `extern "C"` functions under this convention. libc's `_start` keeps the pointer and pushes the arguments again for `__taaj_c_start`.

**k175-6a's two, still to implement:**
- a signal handler is entered with eax = the signal and edx = the context;
- debug reads eax, ebx, ecx, edx, esi, edi and ebp from the Context's first seven slots.

## Bugs

None in the existing code for the CPUs it runs on: every change keeps the 64-bit layouts and values (the assertions above say so in every 64-bit build). What building for i686 found, each fixed above:
- libc/src/threads.rs:390 and 410, `cannot find value size / tp_offset / block_offset / range`: `area_layout` and `reserve_range` with no x86 arm.
- threads.rs:513 and 671, `used binding tp / pointer isn't initialized`: `thread_pointer` and `current` with no x86 arm. 533 and 549, unused `record` and `tp`: `tls_area`'s TCB with no x86 arm.
- libc/src/statvfs.rs:53-59, `mismatched types` (u64 into c_ulong), seven fields.
- threads.rs:2649 and 2651, `assertion failed: size_of::<Condition>() == 16`, `size_of::<Attributes>() == 56`.
- libc/src/font_files.rs:187, `assertion failed: size_of::<ttf::c::TaajGlyph>() == 32`.
- libc/src/stack.rs:26, `literal out of range for usize`. It showed only once the rest compiled.

Found by reading, with no error to show it, each wrong on i686 only:
- the program headers read as ELF64 (`read_template`, `main_stack`);
- the times as `c_long`: timespec, stat's times, utime's utimbuf, utimes' timevals, `time()`;
- `struct timeval`'s `long tv_sec` in sys/time.h, beside a 64-bit time_t;
- `fsblkcnt_t` and `fsfilcnt_t` 32-bit;
- no `_start`;
- `uname -m`'s "x86_64".

## What is still missing

- **The kernel's side** of the contract above: k175-5b, including `ENTRY_STACK_GAP` = 20.
- **Linking for i686.** libc.a for i686 is built and has no unresolved symbol but `main` and `_GLOBAL_OFFSET_TABLE_`, the linker's. Nothing is linked against it yet: that needs user.ld for i686, and the C programs linked as cprogs64 links them.
- **Dynamic loading on i686** (dlopen, imaged's images, `__tls_get_addr`):
  - dynamic.rs, symbols.rs and imaged.rs read ELF64 only;
  - `__taaj_tlsdesc_static` has no x86 case;
  - i386's GNU TLS calls `___tls_get_addr` with its argument in eax.

  Late images stay 64-bit (k175-3: R_TAAJ_IMAGE_BASE has no ELF32 form). A static i686 program does not need them.
- **The rest of the Rust half's `c_long`s** were read only where a C type changed: time_t, timeval, the statvfs counts. clock_t, struct tms, sysconf's answers and struct rusage's counts are `long` in the headers too, and right as `c_long`.
- **The C half's `long`s**, which k175-6a began. Not touched here, apart from timeval: the 306 files compile for i686 with `-Werror` after it.

## Testing note

- **Nothing to boot**: the i686 kernel does not run programs yet (k175-5b). On the 64-bit machines every type, layout and value is what it was: TimeT, FsCount and `Timeval` are the `long`s and `unsigned long`s they replace. The `const` assertions hold the 64-bit layouts in every build. Nothing was booted for this entry (another process runs the boot tests).
- **Builds:**
  - `make check-i686`: passes in about 30 seconds from a warm cache. It covers:
    - abi for i686 and ARMv7-A;
    - user's library and all programs checked for i686;
    - libc's Rust half built for i686 with no errors and no warnings;
    - crypto's audited C for i686;
    - libc's 306 C files and the 30 C programs compiled for i686 with `-Werror`;
    - libc.a for i686 put together: 359 members.
  - `cargo check` of taaj-libc for i686: 0 errors (16 before).
  - `make user64 cprogs64`: passes, no warnings. x86_64's user programs, libc's Rust half with the 64-bit assertions, libc.a, and the C programs. It was run twice, the second time after the last change.
- **Host tests:**
  - `make libc-test`: passes (exit 0). The host's C tests with ASan and UBSan: stdlib, stdio, time, format, scan, math, libm and ld128, complex, unix, inet. Also the Rust unit tests in it, every one "ok".
  - The layouts are compile-time assertions, checked by the builds above for both widths. There is no host test of libc's TLS for i686: the code is x86_64's with GS for FS, and its first test is the tester's boot once k175-5b runs programs.
