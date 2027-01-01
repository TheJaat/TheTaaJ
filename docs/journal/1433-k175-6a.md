# K175, k175-6a: debug, gs and peek for i686, libc's headers for ILP32, libc's C half and the C programs compiled for i686

*Journal entry · TheJat-WSL, 2026-12-25. On k175-1 (entry NNN-k175-1), main merged in. TheTaaJ only: user/src/bin/{debug,gs,peek}.rs, libc/include (9 headers), libc/c (10 files), libc/programs (4 programs), Makefile. The kernel is k175-1's, unchanged. Built and host-tested; nothing to boot.*

## Why

k175-6 is "programs for i686: user's programs, libc's headers for ILP32" (k175-design-1's order table). Its half that building alone can verify is this step. k175-1 measured what stood in the way:
- 205 of user's 208 programs checked for i686; `debug`, `gs` and `peek` needed an i686 case of their own.
- libc's headers were LP64 throughout: `int64_t` a `long`, `LONG_MAX` 2^63-1, `time_t` and `off_t` `long`, `jmp_buf` with no i686 size (the design's "User space and libc").

The other half, the tester's boot, needs the i686 kernel (k175-5).

## What was done

**The three programs** (user/src/bin). Their x86_64 code is unchanged; each has a `target_arch = "x86"` case beside it:
- `debug`:
  - The breakpoint is `int3`, the same byte as on x86_64 (`abi::debug::BREAKPOINT_X86_64`).
  - The registers shown are eax, ebx, ecx, edx, esi, edi and ebp, read from x86_64's first seven places in `signal::Context`. This is the layout k175-5's kernel must fill: the 32-bit registers zero-extended in those places, the r8-r15 places unused.
  - A register is printed as wide as the CPU's word: 8 hex digits on i686, 16 as before on 64 bits. The output on x86_64 is unchanged (`{:#0width$x}` with width 18 is `{:#018x}`).
- `gs`: on i686 it prints why there is nothing to test, and ends with 0. The x86_64 test checks `swapgs`, and i686 has no `swapgs`. There GS is the program's own segment, its thread pointer (the design: "a GDT entry per CPU, rewritten on each switch, loaded into GS"), and the kernel does not reach its per-CPU data through it. The x86_64 code (`mov gs`, the read at gs:0x5a5 that must fault) is cfg'd to x86_64.
- `peek`: the kernel's code address is a constant per width. It is 0xFFFF_FFFF_8010_0000 on 64 bits, and 0x8010_0000 on 32 bits: the design's 2/2 split, with the image linked at physical 1 MiB in the kernel's half. The line it prints on x86_64 reads as before (`{:#x}` of the same number).

**libc's headers, ILP32 beside LP64.** The two are told apart by `__SIZEOF_LONG__ == 4`. Clang, GCC and TCC all define it (TCC in tccpp.c). A compiler without it gets the LP64 types, which is what every header said before. On the 64-bit machines every type and constant is what it was.
- `stdint.h`:
  - `int64_t`/`uint64_t` are `long long` on ILP32.
  - `intptr_t`/`uintptr_t` are `int`, as the compilers' own `__INTPTR_TYPE__` on i686, so that printf's format checks agree.
  - `intmax_t` and `int_fast64_t` are `int64_t`.
  - The 64-bit limits take `LL`/`ULL`. `INTPTR_*`, `PTRDIFF_*`, `SIZE_MAX` and the fast 16- and 32-bit limits are 32-bit on ILP32. `INT64_C`/`UINT64_C`/`INTMAX_C` use `LL`.
- `inttypes.h`: the 64-bit and max macros are written with `__PRI64` ("l" or "ll"), and the pointer ones with `__PRIPTR` ("l" or "").
- `limits.h`: `LONG_MIN`/`LONG_MAX`/`ULONG_MAX` per width.
- `sys/types.h`:
  - `ssize_t` is `int` on ILP32, as size_t is `unsigned int` there.
  - `off_t` and `time_t` are `long long`: 64 bits everywhere, so 2038 is no limit on i686 either.
  - `dev_t`, `ino_t`, `nlink_t`, `blksize_t` and `blkcnt_t` are 64-bit: the Rust half fills `struct stat` with u64s and i64s (libc/src/status.rs).
- `time.h`: `time_t` as in sys/types.h. `stdio.h`: `ssize_t` as in sys/types.h, and `fseeko`/`ftello` with a 64-bit offset on ILP32.
- `signal.h`: `sigset_t` is `unsigned long long` on ILP32. Signals go to 63 (`SIGRTMAX`), so a 32-bit set could not hold them.
- `setjmp.h`: `jmp_buf` is 6 words on i686 (ebx, esi, edi, ebp, esp and the return address). `sigjmp_buf`'s mask is a 64-bit set.
- `fenv.h`: i686 as x86_64. The programs and libc are SSE2 there too (targets/i686-unknown-none-hardfloat.json), and long double is the x87's.

**libc's C half, for i686:**
- `setjmp.c`: setjmp and longjmp for i686 in i386's convention (the arguments on the stack). It is position-independent as written.
- `signal.c`:
  - `__taaj_signal_entry` for i686. The convention it assumes, which k175-5's delivery is to match: the kernel enters with the signal in eax and the context in edx, the stack pointer at the context, 16-byte aligned.
  - The vector registers are kept with xsave or fxsave, as on x86_64 (`find_xsave` now runs on i686 too). `__taaj_signal_xsave` is read relative to a label, since i686 has no rip-relative address.
  - `signal_return` (37) goes through the 32-bit trap as abi's ARGUMENTS documents it: `int 0x80`, the number in eax, and in ebx the address of six u64s, here the context and then zeros.
  - The 64-bit words used atomically (the signal sets, a kept entry's word and target) are of types aligned to 8 (`aligned_set`, `aligned_u64`, `aligned_i64`). i686 gives a 64-bit integer 4-byte alignment in a structure and behind a pointer, and clang then turns the atomic access into a call to `__atomic_load_8` and its kin, which libc does not have. On 64 bits these types are the plain ones.
  - The sets are built from `(sigset_t)1`, not `1UL`.
- The x87's long double on i686 as on x86_64: format.c (printf's `%Lf`), float.c (its precision, and fabsl's sign byte), complex_ops.c (`__mulxc3`/`__divxc3`). musl.h's spin hint is `pause`, not `yield`.
- `stdlib.c`:
  - One parser in `unsigned long long` for strtol, strtoul, strtoll and strtoull, each with its own limits.
  - `strtoll`/`strtoull` were strtol/strtoul under other names ("long long is the same size as long on both of TheTaaJ's machines"), and `strtoimax`/`strtoumax` too. They are now real, and the max pair calls the long long one.
- `time.c`: the day and second counts of gmtime_r, the civil-date conversions, the time-zone rule days and mktime's local seconds are in `long long`. They were `long`, and a 64-bit time_t would have been cut to 32 bits there.
- `stdio.c`: `fseeko` takes an off_t. On i686 an offset beyond a long is EOVERFLOW, since stdio keeps its place in a long.

**The C programs** (libc/programs), where they assumed a 64-bit long or size_t:
- `cmem`'s random numbers are a `uint64_t`. Its "huge" test asks for 3 GiB on 32 bits, more than a program's 2 GiB (1 TiB on 64 bits, as before).
- `cfile`'s ENOMEM test: the same.
- `cwords`' FNV-1a hash is in `unsigned long long`.
- `clib`'s timed-wait check counts in `long long`. Its placement line says on 32 bits that there is no 4 GiB line to tell a random place by.
On 64 bits each computes and prints what it did.

**`make check-i686`** now also:
- checks every program of user's for i686 (`cargo check --lib --bins`);
- compiles every file of libc's C half (LIBC_C_X86, 306 files) for i686 with `TAAJ_I686_CFLAGS`: the x86_64 flags for `i686-unknown-none-elf`, `-march=pentium4` (the Rust programs' CPU), `-Werror`;
- compiles the 30 C programs (C_PROGRAMS) the same way.

It still builds into build/i686-check, offline, and takes about 22 seconds from a warm cargo cache. The C is compiled, not linked: the Rust half of libc does not build for i686 yet (below).

## Bugs

None in the existing code for the CPUs it runs on. Everything changed was right where long is 64 bits. What building for i686 found (clang's and rustc's errors, `-Werror`), each fixed above:
- libc/c/libm/libm.h:147-150, `shift count >= width of type`, in 181 of the 306 files: `uint64_t` was `unsigned long`.
- libc/c/time.c:52, `result of comparison of constant 784350000000 with expression of type 'long' is always false`: gmtime_r's days in a long.
- libc/c/signal.c:921, 955-958 and more, `misaligned atomic operation may incur significant performance penalty; the expected alignment (8 bytes) exceeds the actual alignment (4 bytes)`.
- libc/c/float.c:540, `array index 15 is past the end of the array (that has type 'unsigned char[12]')`: fabsl's sign byte was AArch64's on any CPU but x86_64.
- libc/c/format.c:578, complex_ops.c:125, fenv.h:88, setjmp.c's #error: no case for i686.
- libc/c/musl/random.c:67, `invalid instruction mnemonic 'yield'`.
- libc/programs: cmem.c:342 and 413 and cfile.c:224 (`shift count >= width of type`), cwords.c:56 (`changes value from 14695981039346656037 to 2216829733`), clib.c:1963 and 5913.
- user/src/bin: gs.rs:35 and 39 (`type u64 cannot be used with this register class`), peek.rs:13 (`literal out of range for usize`), and debug.rs's `REGISTERS` and `BREAKPOINT` (no x86 case).

Found by reading, with no error to show it: strtoll and strtoull as strtol and strtoul, which would have cut every long long to 32 bits on i686.

## What is still missing

- **libc's Rust half for i686** (`cargo check` of taaj-libc for i686): 16 errors.
  - threads.rs (390, 410, 513, 533, 549, 671, 2649, 2651): the thread pointer and TLS block, with no x86 case. That needs k175-5's GS convention.
  - statvfs.rs:53-59: `c_ulong` fields filled from u64.
  - Two layout assertions: threads.rs's `Condition` (16) and `Attributes` (56), and ttf's `TaajGlyph` (32), at font_files.rs:187.
  - Not an error, but wrong on i686: the Rust half writes `struct timespec`'s seconds and stat's times as `c_long` (system.rs:119 and 165, threads.rs:2279, poll.rs:312, status.rs:32), where the header's time_t is now 64-bit. These are to become an i64 (time_t) when the Rust half is built for i686.

  Until that half builds, libc.a for i686 cannot be put together and nothing links. The C objects also need `__divdi3`/`__udivdi3`/`__moddi3`/`__umoddi3`, which the Rust half's compiler-builtins gives.
- **The rest of the C half's `long`s**, read for "long is 64 bits" where no compiler warns:
  - stdio keeps a file's place in a long, so on i686 stdio cannot seek past 2 GiB (fseeko says EOVERFLOW);
  - `clock_t` stays `long`: microseconds, so it wraps after about 35 minutes on i686, as on Linux's i386.
  
  The design counted 421 `long`s. Only those clang flagged or that sit on a type changed here were read.
- **The two conventions assumed here, for k175-5 to implement:** debug's register places in the Context, and the signal entry's eax/edx.
- **Linking** the Rust programs for i686 (they are checked, not built) needs the i686 `user.ld` and the loader's ELF32 (k175-3).

## Testing note

- **Nothing to boot**: no 32-bit kernel exists yet. On the 64-bit machines every header type and constant is what it was. The C changes compute the same there, and the programs print the same. Nothing was booted for this entry (another process runs the boot tests).
- **Builds:**
  - `make check-i686`: passes. abi for i686 and ARMv7-A; user's library and all 208 programs checked for i686, with no errors and no warnings; libc's 306 C files and the 30 C programs compiled for i686 with `-Werror`.
  - `make user64 cprogs64`: passes, no warnings. x86_64's user programs (debug, gs and peek among them), libc's Rust half and libc.a, and the C programs.
  - `cargo check` of taaj-libc (the Rust half) for i686: 16 errors, listed above. Measured only, not part of `check-i686`.
- **Host tests:**
  - `make libc-test`: passes. stdlib 7899 checks (strtol/strtoul against the host's), stdio 151, time 2840848, format 4154, scan 200461, math, libm, complex, unix 351, inet 275635, and the Rust unit tests in it.
  - debug, gs and peek have no host tests (programs for TheTaaJ only). x86_64's build of them is the check above.
