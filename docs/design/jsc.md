# JavaScriptCore alone on TheTaaJ: phase 3 of the WPE port (webkit-1)

*Design note · TheJat-WSL, 2027-01-01, branch `webkit-1`. Phase 3 of `docs/design/webkit.md` §7: "`jsc` runs a part of JSC's tests and of test262 in a boot; GC thread suspension stressed; LLInt's speed measured against Linux". It works under the decisions in that note's §9: LLInt only and no JIT (decision 1), libpas with Gigacage (decision 8), and `-j4` under a memory cap only while no QEMU runs (decision 3). The source is WPE WebKit 2.54.6, the tarball already checked in `docs/design/webkit.md` §1. Paths below are inside `Source/`. Each fact was read from the release. An independent reviewer checked this note in three rounds before any code was written, until no blocking issue was left.*

## 1. What is built

**`jsc` alone: CMake's `PORT=JSCOnly`, not WPE.**

- **Why JSCOnly.** WPE's CMake finds every WPE dependency before it builds anything (`OptionsWPE.cmake`: GLib, libsoup, Epoxy, libxkbcommon and the rest). Several of those ports are not built for this tree yet. JSCOnly asks only for Threads and ICU (`cmake/OptionsJSCOnly.cmake`).
- **What it shares with phase 4.** JSCOnly compiles the same `Source/WTF`, `Source/bmalloc` and `Source/JavaScriptCore` sources from the same `Sources.txt` lists. So the `OS(TAAJ)` patch and the allocator port are what WPE will compile. Only the platform source lists differ:
  - WPE's WTF adds `glib/` (RunLoopGLib, FileSystemGlib, TimeZoneGLib);
  - JSCOnly's generic event loop takes `generic/RunLoopGeneric.cpp`, `generic/WorkQueueGeneric.cpp` and `generic/MainThreadGeneric.cpp`.

  Phase 4 builds and tests the GLib ones.
- **Options, set for TheTaaJ inside `OptionsJSCOnly.cmake`.** They are set with `WEBKIT_OPTION_DEFAULT_PORT_VALUE`, because WebKit's private options cannot be set from the command line:

  | Option | Value | Why |
  |---|---|---|
  | `ENABLE_JIT`, `ENABLE_DFG_JIT`, `ENABLE_FTL_JIT` | OFF | decision 1. `ENABLE_C_LOOP` stays OFF: LLInt is assembled ahead of time into `.text` (webkit.md §4) |
  | `ENABLE_WEBASSEMBLY` | OFF | With C_LOOP off it defaults ON (`WebKitFeatures.cmake:129-133`). With no JIT, IPInt would be its only tier. IPInt's default memory is "fast memory", a huge PROT_NONE reservation whose bounds checks are SIGSEGV handled by `wasm/WasmFaultSignalHandler.cpp`. That handler reads and rewrites the faulting thread's registers through `MachineContext`, which exists only with `HAVE(MACHINE_CONTEXT)`, and TheTaaJ has no `ucontext.h`. WebAssembly comes later, with bounds-checked memory or a TheTaaJ machine context, as its own reviewed step |
  | `ENABLE_SAMPLING_PROFILER` | OFF | It also needs `MachineContext` (`runtime/SamplingProfiler.cpp:404-411`) |
  | `ENABLE_REMOTE_INSPECTOR`, `ENABLE_JSC_GLIB_API`, `ENABLE_FUZZILLI` | OFF | JSCOnly's defaults, kept |
  | `ENABLE_API_TESTS` | OFF | `OptionsJSCOnly.cmake:48` sets it ON for every non-Windows system. The gtest tests are host programs |
  | `ENABLE_STATIC_JSC` | ON | decision 4: static first |
  | `USE_SYSTEM_MALLOC` | OFF | decision 8: libpas (§4) |
  | `USE_SYSTEM_UNIFDEF` | ON | The bundled unifdef would be compiled for TheTaaJ and could not run on the host |
  | `EVENT_LOOP_TYPE` | Generic | as above |

- **Built:** the target `jsc` only (`ninja jsc`), with `CMAKE_BUILD_TYPE=Release` (assertions off, as Linux distributions ship it).

## 2. `OS(TAAJ)`: how TheTaaJ is named, and where

TheTaaJ's compiler targets are `x86_64-unknown-none-elf` and `aarch64-unknown-none-elf`. Clang predefines neither `__unix__` nor an OS macro for them. TheTaaJ's C++ flags add `-D__TAAJ__` (`TAAJ_CXX_BASE` in the Makefile), and the toolchain file (§6) adds it to the C flags too.

**`__unix__` is not defined.** It would switch on Unix paths in libc++ and elsewhere that nobody has checked. Instead, TheTaaJ is named in WebKit's own macros:

- `WTF/wtf/PlatformOS.h`: `WTF_OS_TAAJ` from `__TAAJ__`, and `OS(TAAJ)` added to the `OS(UNIX)` list. That gives `USE(PTHREADS)`, `HAVE(PTHREAD_SETSCHEDPARAM)`, `HAVE(STACK_BOUNDS_FOR_NEW_THREAD)` and the POSIX source lists.
- `bmalloc/bmalloc/BPlatform.h`: `BOS_TAAJ`, and `BOS(UNIX)` from it.
- `libpas/src/libpas/pas_platform.h`: `PAS_OS_TAAJ`, and `PAS_OS(UNIX)` from it.
- CMake: `CMAKE_SYSTEM_NAME TheTaaJ`, from the Qt port's `Platform/TheTaaJ.cmake`, which sets `UNIX`. Without `UNIX`, `WebKitCommon.cmake:200-213` stops with "Unknown OS".

**The rule for every arm: TheTaaJ is not Linux.** `OS(TAAJ)` is never made an alias of `OS(LINUX)`. It is added by hand only to the arms below, each checked against TheTaaJ's C library. Everything else takes WebKit's generic Unix arm, which compiles and does something sound. The list of `OS(TAAJ)` arms:

| Where | What TheTaaJ does there | Why |
|---|---|---|
| `WTF/wtf/InlineASM.h` `LOCAL_LABEL_STRING`, `HIDE_SYMBOL` | the ELF arm: `".L" #name`, `.hidden` | Without it `LOCAL_LABEL_STRING` is undefined and LLInt does not compile |
| `JavaScriptCore/offlineasm/arm64.rb` `globaladdr` | the Linux arm: `adrp :got:` and `ldr :got_lo12:` | Otherwise it emits `#error Missing globaladdr implementation`. In a static link, lld resolves the GOT entries at link time. `x86.rb` uses `@GOTPCREL` on every ELF system already |
| `JavaScriptCore/CMakeLists.txt` `OFFLINE_ASM_FORMAT_ARGS` | `--binary-format=ELF` for `TheTaaJ` as for Linux | It only adds ELF `.type`/`.size` directives to LLInt's symbols, so stack traces and debuggers can name them |
| `WTF/wtf/PlatformRegisters.h` | no `<sys/ucontext.h>` (TheTaaJ has none); a TheTaaJ `struct PlatformRegisters { void* stackPointer; uintptr_t calleeSaved[N]; }` | §3 |
| `WTF/wtf/posix/ThreadingPOSIX.cpp` signal handler | the callee-saved registers are copied into `PlatformRegisters` with inline assembly, then the stack pointer is read | §3 |
| `WTF/wtf/NumberOfCores.cpp` | `sysconf(_SC_NPROCESSORS_ONLN)`, as Linux does. TheTaaJ's libc counts the thread's CPU affinity (`libc/src/system.rs`) | The generic arm says 1 core |
| `WTF/wtf/CurrentTime.cpp` | MonotonicTime, ApproximateTime and ContinuousTime from `clock_gettime(CLOCK_MONOTONIC)` | The generic arm uses the **time of day** for monotonic time, with an unlocked static. TheTaaJ has no `CLOCK_MONOTONIC_COARSE` or `CLOCK_BOOTTIME`, so the one monotonic clock serves all three (whether it counts through a sleep is the kernel's clock's property, the same for all three) |
| `WTF/wtf/posix/CPUTimePOSIX.cpp` `CPUTime::forCurrentThread` | `getrusage(RUSAGE_THREAD)`, which on TheTaaJ is the **process's** CPU time: the kernel keeps no thread's time (`libc/src/system.rs`) | TheTaaJ has no `CLOCK_THREAD_CPUTIME_ID`. JSC uses a thread's CPU time for the watchdog and jsc's `JSCTEST_timeout`: counting the whole process's time ends a script early, never late |
| `WTF/wtf/AvailableMemory.cpp` `computeAvailableMemory` | `getrlimit(RLIMIT_AS)`: the process's own memory limit (`libc/src/system.rs`: MEMORY_LIMIT) | `_SC_PHYS_PAGES` does not exist. The process's limit is also the right figure for GC heuristics: a process cannot use more |
| `WTF/wtf/AvailableMemory.h`/`.cpp` `memoryStatus()` | a footprint of 0, as generic systems report | `generic/MemoryFootprintGeneric.cpp` calls `memoryStatus()`, declared only for iOS, Linux and FreeBSD: a compile error. TheTaaJ's libc has no C call for the kernel's MEMORY_USED, and `getrusage` keeps no memory counts. A libc call for it is a follow-up (the footprint feeds the memory-pressure handler, which is the generic one here and does nothing) |
| `WTF/wtf/RandomDevice.cpp`, and bmalloc's `bmalloc/CryptoRandom.cpp` | `getentropy` in 256-byte pieces; a failure crashes, as both `/dev/urandom` arms do | A Web process has no files, so it cannot open `/dev/urandom`. getentropy is TheTaaJ's one source of randomness (libgcrypt's port uses only it). bmalloc's copy seeds the Gigacage's slide (`Gigacage.cpp:112,156`), so without it the cage would crash at set-up in a process with no files, and read the file service's device in one with files |
| `libpas/src/libpas/pas_random.h` `pas_get_secure_random` | `arc4random_uniform`, as Darwin and FreeBSD: TheTaaJ's libc has it, from getentropy | Otherwise libpas's "secure" random is xorshift with a fixed seed (42) |
| `libpas/src/libpas/pas_thread_local_cache.c:282` | no `pthread_getname_np` (TheTaaJ has none, and C refuses an undeclared call): the name is left empty | a compile error otherwise |
| `WTF/wtf/posix/OSAllocatorPOSIX.cpp` | decommit and `hintMemoryNotNeededSoon` by `madvise(MADV_DONTNEED)`, as on Linux; the `MAP_FIXED` guard-page path (used only with JIT or Wasm) a `RELEASE_ASSERT_NOT_REACHED` | The generic arm's decommit does nothing, so freed JSC memory would never go back |
| `WTF/wtf/WTFConfig.cpp` `permanentlyFreezePages`, and LLInt's opcode config (`llint/LLIntData.cpp`) | frozen by `taaj_freeze` (§4: MEMORY_PROTECT's new FROZEN flag) | §4's freezing |
| `JavaScriptCore/heap/BlockDirectory.cpp` `updatePercentageOfPagedOutPages` | the arm with no `mincore`, as QNX and Haiku have | TheTaaJ has no mincore. Its reserved memory is never paged out (K208), so "paged out" is always 0 |
| `JavaScriptCore/runtime/Options.cpp:1104` | `JSC_*` environment options are read, as on Linux | A program's environment comes from its starter, which chose its argv too. §7's test caps use them |
| `JavaScriptCore/runtime/Options.cpp` `computeNumberOfGCMarkers` | at most 4 on TheTaaJ | §5 |
| bmalloc and libpas | §4 | |

**What is left as the generic arm, knowingly:**

- **Thread names** are not set. `pthread_setname_np` does not exist, and Linux's arm is `prctl`.
- **`WTF::StackTrace`** gives no frames: there is no `execinfo.h`. A crash prints no WebKit backtrace; the kernel's own crash report still names the pc.
- **`Thread::currentID`** is the generic arm's counter, not a kernel thread id.
- **Stack bounds** (`WTF/wtf/StackBounds.cpp`) come from `pthread_getattr_np`, which TheTaaJ has for the main thread and every pthread. The main thread's answer comes from PT_GNU_STACK and `_start`'s top (`libc/src/threads.rs`). The Linux-only rlimit adjustment for the main thread is skipped, which is right: TheTaaJ's main stack does not grow.

## 3. How the garbage collector stops threads

JSC's collector is conservative for stacks. To find roots on another thread it suspends that thread, reads its registers and scans its stack from the stack pointer up (`heap/MachineStackMarker.cpp`, `WTF::Thread::suspend`, `getRegisters`). It does this at every collection for every thread registered with the heap. With concurrent GC (JSC's default, kept), the collector thread also stops the mutator thread (the main thread) this way.

**TheTaaJ's kernel has no "suspend a thread and read its registers" call for the process itself.** Its only one is the debugger's `process_debug` (`abi/src/debug.rs`). That needs `rights::DEBUG`, which only the process's starter holds, and it stops the whole process, the collector too. So the POSIX path is kept, as `docs/design/webkit.md` §2 says.

**How WTF's POSIX path works** (`WTF/wtf/posix/ThreadingPOSIX.cpp`):

1. `suspend` sets a global target and sends SIGUSR1 with `pthread_kill`. SIGUSR1 can be changed with `JSC_SIGNAL_FOR_GC`.
2. On the target, the handler records a `PlatformRegisters` and `sem_post`s a global semaphore, then `sigsuspend`s with every signal blocked but SIGUSR1.
3. `suspend` waits on the semaphore. `resume` sends SIGUSR1 again; the handler's nested invocation returns at once, `sigsuspend` returns, the outer handler posts again and returns.
4. Without `HAVE(MACHINE_CONTEXT)`, `PlatformRegisters` is only the handler's approximate stack pointer. The scan from there to the stack's top must therefore cover every register the interrupted code held.

**Why that is sound on TheTaaJ, and the gap closed:**

- **A signal the kernel delivers** writes the thread's whole integer register context onto the thread's own stack, below its stack pointer (`kernel64/src/signals.rs` `deliver_with`). libc's entry then saves the floating-point and vector registers on the same stack before the handler runs. So everything is above the handler's stack pointer, and the scan covers it. WTF already checks that the handler runs on the thread's own stack and retries otherwise (the `m_stack.contains` test, for an alternate signal stack).
- **A signal libc delivers itself** (`libc/c/signal.c` `deliver` with no context) is the gap. This happens when the target had SIGUSR1 blocked at the send and later unblocks it (`sigprocmask` or `pthread_sigmask` runs `deliver_pending`), or in a hand-off's tail. The handler then runs as an ordinary call chain from inside libc, and no register context was saved. **Callee-saved registers** (x86-64: rbx, rbp, r12-r15; AArch64: x19-x29, d8-d15) may still hold pointers that the outer frames live in, never spilled by any frame between. Caller-saved registers are dead across a call, so only callee-saved ones matter.
  - **Another libc delivery, the most frequent: deferral.** A signal that arrives while the thread holds one of libc's own locks (the heap's, on every malloc and free; the descriptor table's; a QuietMutex) is kept and run later by `__taaj_signal_run_waiting`, again with no context (`libc/c/signal.c:1488-1532`, `libc/src/threads.rs:975-990`, `libc/src/descriptors.rs:527-541`). The same gap, reached far more often.
  - **The fix, in the `OS(TAAJ)` arm of the handler, covering both:** TheTaaJ's `PlatformRegisters` holds the stack pointer **and a copy of every callee-saved register** (x86-64: rbx, rbp, r12-r15; AArch64: x19-x29 and the low 64 bits of d8-d15), taken by a few lines of inline assembly at the handler's start, before any call. JSC copies the `PlatformRegisters` it gets from `getRegisters` and scans it conservatively with the stack (`heap/MachineStackMarker.cpp`, `tryCopyOtherThreadStack`), as it does Darwin's thread state. The struct lives in the handler's frame, and `m_platformRegisters` points at it until after `sigsuspend` returns, so nothing can reuse its slot while the collector reads it. At the handler's start each callee-saved register holds either the interrupted code's value or, if a libc frame in between reused it, a value that frame saved on the stack, which the scan covers. The handler's own prologue may set a register before the copy too (the frame pointer, and the stack protector's guard address: seen on x86-64 as rbp and r15), having pushed the interrupted value in the handler's frame, which lies above the recorded stack pointer and is scanned. So the copy plus the scan see every live value. Caller-saved registers are dead across the calls that led here. In the kernel-delivered case the copy is redundant and harmless.
  - The test (§7's `suspend-test`) checks the copy directly (each value in the copy or the handler's own frame, most in the copy), and the synchronous, the deferred and the kernel-delivered case.
- **Threads asleep in the kernel.** A thread waiting in a futex, a `sem_wait` or a read is woken by the send. The kernel wakes every thread of the process for a caught signal (`process.rs` `decide_signal`). libc routes a thread-directed signal to its thread: a thread that takes one meant for another hands it on (`hand_off`) with SIGNALS_REFUSE. Nothing in that path waits for a thread that never returns to user mode, as long as the target does not block SIGUSR1.
- **`sem_post` in a handler** is an atomic add and a futex wake (`libc/src/semaphores.rs`), safe from a handler. `sigsuspend` with a nested handler, and a second signal during a handler, are what libc's signal tests already cover.
- **Cost.** Each suspension is a `pthread_kill` (a system call), a delivery, two `sem` handshakes and a resume. It is measured in the boot (§7): GCs per second on a steady allocation load with concurrent GC on and off.

**Risk, with a fallback that is not taken now.** If suspension by signals is too slow or shows a race that libc cannot fix, the other way is a kernel call that suspends one thread of the calling process and gives its registers, as Mach's `thread_suspend` and `thread_get_state` do. It would be restricted to threads of the calling process, its targets' registers returned as a `signal::Context`, with its own design and review. It is not built in phase 3.

## 4. The allocator: libpas with Gigacage (decision 8)

**libpas is usable on TheTaaJ with Linux's memory paths, and `MAP_FIXED` is never needed.** On Linux, libpas and bmalloc:

- get memory with `mmap(PROT_READ|PROT_WRITE, MAP_PRIVATE|MAP_ANON|MAP_NORESERVE)`;
- decommit with `madvise(MADV_DONTNEED)`, expecting zeros on the next touch;
- zero-fill with `madvise(MADV_DONTNEED)` too (only other systems use `mmap(MAP_FIXED)` over the range);
- commit with `MADV_DODUMP`, which does nothing useful on TheTaaJ;
- use `mprotect(PROT_NONE)` for guard pages.

(`bmalloc/libpas/src/libpas/pas_page_malloc.c`, `bmalloc/bmalloc/VMAllocate.h`.) TheTaaJ's libc maps each onto the kernel:

- `mmap` of anonymous memory is MEMORY_RESERVE, zero-filled lazily;
- `MADV_DONTNEED` is MEMORY_DISCARD: frames freed, zeros on the next touch;
- `mprotect` is MEMORY_PROTECT, a real fault afterwards;
- `munmap` of part of a mapping discards it and revokes access, and the address range stays reserved until the whole mapping goes (journal 102). Partial unmaps are what bmalloc's aligned allocation (`tryVMAllocate(align, size)`) uses.

**Changes, smallest set.**

WebKit's side (the patch, under `BOS(TAAJ)` / `PAS_OS(TAAJ)`):

- `BPlatform.h`: `BENABLE_LIBPAS` and `GIGACAGE_ENABLED` for TheTaaJ on x86-64 and ARM64.
- `pas_page_malloc.c` and `VMAllocate.h`: Linux's arms (MAP_NORESERVE, the `MADV_DONTNEED` zero-fill and decommit), without Linux's `prctl(PR_SET_VMA_ANON_NAME)` naming.
- `pas_lock.h`/`pas_lock.c`: the futex lock, through TheTaaJ's futex (libc below). Otherwise it is `#error "No pas_lock implementation found"`.
- `pas_monotonic_time.c`: `clock_gettime(CLOCK_MONOTONIC)`.
- `pas_committed_pages_vector`: no `mincore`. Every page of a reservation counts as committed: TheTaaJ never pages reserved memory out.
- **Gigacage's cage:** `Gigacage.cpp` asks `tryVMAllocate(64 GiB aligned, 64 GiB)`, which maps 128 GiB and trims (no runway in 2.54.6; `Gigacage.h:57-66`). On TheTaaJ it asks libc for one 64 GiB reservation aligned to 64 GiB instead (below): no trim, and no dead 64 GiB.
- **A failed cage still crashes.** `GIGACAGE_ALLOCATION_CAN_FAIL` is 1 only on Linux, where a failure silently runs without the cage. On TheTaaJ it stays 0: a process without its cage does not run. The reservation takes no memory, so it fails only if address space runs out (96 TiB of mapping area).
- **The environment cannot turn the hardening off on TheTaaJ.** `GIGACAGE_ENABLED=no` is ignored (`Gigacage.cpp:285`). bmalloc's switches that send every allocation to the system heap are ignored too (`Environment.cpp`: `Malloc*`, `MallocStackLogging=lite`, `WebKitSystemHeapOverrideEnablement`). JSC's `JSC_*` tuning options are read (§2), but none turns off the cage or libpas.
- **`vmRevokePermissions` checks its result on TheTaaJ** (`VMAllocate.h:278-281` ignores mprotect's return), so the cage's guard tail cannot silently stay accessible.
- **No executable memory:** `jsc`'s manifest never has the `jit` right, so libc's `mmap` and `mprotect` refuse PROT_EXEC (`libc/c/mmap.c`), and the kernel refuses READ_EXECUTE without the jit handle. W^X holds as for every program.

TheTaaJ's libc:

- `sys/mman.h`: `MADV_FREE`, `MADV_DONTDUMP` and `MADV_DODUMP`, with Linux's numbers. They succeed and do nothing, as every advice but DONTNEED already does. MADV_FREE is used only by libpas's probabilistic guard malloc, which is off by default.
- **`void *taaj_mmap_aligned(size_t length, size_t alignment)`**, in `sys/mman.h` as a TheTaaJ extension: anonymous read-write memory, as `mmap(MAP_PRIVATE|MAP_ANON)` gives, whose start is a multiple of `alignment`. `alignment` is a power of two, from the page size to 64 GiB; anything else is EINVAL. It returns MAP_FAILED with errno set. `munmap` gives it back like any mapping. It is recorded in mmap.c's table like an ordinary mapping.
- **`taaj/futex.h`:** `int taaj_futex_wait(const unsigned *word, unsigned expected, const struct timespec *timeout)` and `int taaj_futex_wake(const unsigned *word, int count)`, over the kernel's private futexes (libc's own semaphores use them). `timeout` is relative, NULL for ever. They return 0, or -1 with errno: EAGAIN if `*word` was not `expected`, ETIMEDOUT, EINTR. This is what `pas_lock.c`'s Linux arm does with `syscall(SYS_futex)`.
- **`int taaj_freeze(void *address, size_t length, int protection)`**, in `sys/mman.h`: MEMORY_PROTECT with `access::FROZEN` (below). `protection` is PROT_READ or PROT_NONE. 0, or -1 with EINVAL (not whole pages, not pages of the program's writable image, another protection) or EINVAL too from an old kernel, which refuses the flag.
- **`unsigned taaj_threads_peak(void)`**, in `pthread.h` as a TheTaaJ extension: the most threads this process has had at once, its first included (an atomic maximum kept where libc gives out a thread's signal slot). For §7's thread check.

TheKernel (a commit on its `webkit-1` branch):

- **MEMORY_RESERVE takes an alignment.** Its second argument, `writable` (0 or 1 today; anything else InvalidArgument), becomes flags:
  - bit 0 is writable;
  - bits 8-15 are log2 of the alignment: 0 means the kernel's choice, as now; otherwise 12 to 36 (4 KiB to 64 GiB).
  
  Every other bit or value is InvalidArgument. An old kernel refuses the new values, so a new libc on an old kernel fails cleanly (ENOMEM from `taaj_mmap_aligned`). `reserve_memory` passes the alignment to `Regions::allocate_aligned` (`kernel64/src/process.rs`), which it already calls with 2 MiB or a page. RESERVE_MAX stays 64 GiB.
  - Kernel test: aligned reservations of 4 KiB to 64 GiB land aligned. Refused: bits set outside the fields, an alignment below 12 or above 36, a size over RESERVE_MAX. A 64 GiB aligned reservation can be touched at both ends, discarded and unmapped. The test is in the kernel's existing memory test program (the one that checks MEMORY_RESERVE).
  - **The alignment is at least the kernel's own choice:** a reservation of 64 MiB or more asking for less than 2 MiB still gets 2 MiB, as now (big pages). On a machine whose address space cannot hold the alignment (the 32-bit layouts, RISC-V's SV39), an alignment larger than the mapping area is InvalidArgument.
- **Freezing: MEMORY_PROTECT's `access` gains a flag, `access::FROZEN` (bit 8), with NONE or READ; no new call.** It makes the pages of `start..start+length` read-only (or unreachable) **for good**, one way: no call makes them writable again, and a later MEMORY_PROTECT of a frozen page may only freeze it again to the same or less access. With the flag the call takes, besides reserved memory as now, whole pages of the calling process's main image's writable segments (`.data`, `.bss`); without it, image pages stay refused (BadAddress) as today. Anything else is InvalidArgument.
  - **Why extend, not add.** What exists was checked first. MEMORY_SEAL (J58) seals a whole memory object through its handle, and the main image's data pages are no object the program holds. READ_EXECUTE is one way, but it is code only, under the jit handle. MEMORY_PROTECT already owns "what access a page has", and its `CodeStaysCode` rule is already a one-way state in `Protections`. So the freeze is that call's flag: one more one-way state for reservations, and the image's writable pages as a second kind of range it accepts, only with the flag.
  - **Why:** WTF's config page (`WTF/wtf/WTFConfig.cpp`, `g_config`) holds the Gigacage's base pointers and other security state. Linux and Darwin make it read-only once it is set up (`permanentlyFreezePages`). LLInt's opcode config (`llint/LLIntData.cpp`) is frozen the same way. Without it, one arbitrary write moves the cage. Both are globals in the program's image, written after the start, so the loader's PT_GNU_RELRO (applied before the program runs) cannot cover them. MEMORY_PROTECT acts only on reservations (`process.rs` `reserved_range`), so `mprotect` would fail there, and WTF would crash on its `RELEASE_ASSERT`.
  - **How:** each page of the range already present has its entry made read-only (or empty) with the TLB flushed on every CPU the process runs on. The range is recorded in the process's list of frozen image pages. **Every path that gives an image page access consults that list**, alongside the RELRO ranges (`elf::Image::read_only_after_relocation`):
    - the first touch of a `.bss` page (`zero_fill`, prepaid; `fill` sets ReadWrite unconditionally today, `process.rs:2850-2852`);
    - **a write fault on a page already present and read-only**, which today "only makes it writable" when the frame is the program's own (`written_at_last`, `process.rs:2876-2877, 2943-2950`). Without the check a frozen page would silently become writable again at the next write: the list is checked in `fill` before `written_at_last`;
    - a page still mapped to the shared zero page (`user_page`'s zero-frame case, `process.rs:5398-5400`);
    - pages that come back from the swap pager.

    System calls writing into the program's memory already refuse a present frame without WRITABLE (`user_page`, `process.rs:5424-5426`). The kernel step lists every such path again from the code and checks each. The list is kept small: it merges adjacent ranges and refuses more than 16.
  - **Kernel test:** a frozen page reads its bytes. A write faults (SIGSEGV), and so does a read of a page frozen to nothing. A `.bss` page frozen before its first touch is read-only when filled. A `.bss` page written, then frozen, then written ends the process with SIGSEGV (the write-fault upgrade path). Refused: a range outside the writable image, an unaligned range, a freeze to read of a page frozen to nothing (no freeze ever widens access). Freezing an already frozen page again is allowed and changes nothing. After a swap-out and swap-in the page is still read-only, where the test machine swaps image pages.
  - WebKit's side: `permanentlyFreezePages` calls `taaj_freeze` under `OS(TAAJ)`. `makePagesFreezable` stays a no-op there: it runs before the config is written (`llint/LLIntData.cpp:133`, then `llint_entry` fills the opcode map), and TheTaaJ needs nothing done in advance. `g_config` is already page-aligned and sized to whole pages (`WTFConfig.h:80-81`), and so is LLInt's storage. The boot test checks that a write to `g_config` after `Config::finalize` ends the process with SIGSEGV.


**Costs noted, not changed:**

- Reservations of 64 MiB and up are 2 MiB-aligned, and their first touch of an empty 2 MiB window is filled with a whole big page (`fill_big`). Sparse libpas arenas may cost up to 2 MiB per window touched until a discard splits it. The boot measures jsc's memory use.
- libc's `madvise` and `mprotect` scan the mapping table under one lock, and the kernel walks one reservation at a time. The scavenger's decommits pass through both. It is measured, not optimised now.
- **libpas memory is never swapped** (reserved memory never is, K208), unlike libc's heap. That is good for secrets, and it means a big JS heap gets no relief from swap.

**Threads:** libpas starts one scavenger thread, lazily, and no other unless its status reporter is asked for (it is not: its environment switch is not read, above).

## 5. Threads: fitting well under 63

TheTaaJ's libc gives a process at most 63 threads besides its first (`SLOTS` 64 in `libc/c/signal.c`). The user has not decided on raising it (webkit.md §9's integration list, "GLib, threads").

| Thread | How many in `jsc` (JIT off, Wasm off) |
|---|---|
| main (the mutator; the generic RunLoop) | 1 |
| "JSC Heap Collector Thread" (`Heap.cpp`, an AutomaticThread: started when needed, exits when idle) | 1 per VM |
| "JSC DEBUG Continuous GC" (`Heap.cpp:3294-3296`, only with `--collectContinuously`) | 0 or 1 per VM |
| "Heap Helper Thread": GC markers minus one (`HeapHelperPool.cpp`; `numberOfGCMarkers = min(cores, 8)`, `Options.cpp:436-459`) | up to 3 per process on TheTaaJ (cap below) |
| libpas scavenger | 1 |
| "jsc Timeout Thread" (only with `JSCTEST_timeout`) | 0 or 1 |
| "JSC Agent" (`$262.agent.start` / `$.agent.start`): one thread and one VM each | per agent: 2, or 3 with continuous GC |

**The cap: `numberOfGCMarkers` is at most 4 on TheTaaJ** (`computeNumberOfGCMarkers`, in the `OS(TAAJ)` arm), so at most 3 helpers. The helper pool is shared by the process (`heapHelperPool()`). With `useConcurrentJIT` false there are no JIT worklists. Wasm is off, so its worklist never starts.

**The fixed part** is at most 8: main, its collector, its continuous-GC thread, 3 helpers, the scavenger and the timeout thread. **Agents are what grows it**, by 2 or 3 each, and JSC's own stress tests start many: `stress/stress-agent.js` 1000 (with continuous GC), `stress/numberingSystemsForLocale-*.js` 100, the `waitasync-*-multi-workers.js` tests 10 or more. At the 64th thread `pthread_create` gives EAGAIN, and WTF crashes on it.

**The budget: 32 threads for any test run in the boot, half the limit.** It holds 8 agents with continuous GC.

- **Test selection** (§7) enforces it. The host script runs every candidate test with the host `jsc`, under `--numberOfGCMarkers=4`, the same cap, and reads its peak thread count from Linux's `/proc`. A test that passes 32 is left out, and its name and peak are listed in the manifest's comments.
- **Our own GC stress script** uses 6 agents with continuous GC: 8 + 18 = 26.
- **In the boot**, each `jsc` run reports libc's `taaj_threads_peak()` at exit (below). A run over 32 fails the test.

So `jsc` fits well under 63 in everything the boot runs. `WTF_numberOfProcessorCores` and `JSC_numberOfGCMarkers` can lower it further. The same cap serves the Web process in phase 4, where webkit.md §9's integration list already asks for `JSC_numberOfGCMarkers=2`; that figure is for phase 4 to settle.

## 6. The build

**Host tools.** Ruby (offlineasm and the generators), Perl, Python 3, gperf, unifdef, CMake and Ninja are all on the host (Ruby 3.3, CMake 4.2, Ninja 1.13). ccache is not on this host. The build script uses it if `ccache` is found (`CMAKE_CXX_COMPILER_LAUNCHER`) and otherwise builds without it.

**The offline assembler.**

1. `LLIntSettingsExtractor` and `LLIntOffsetsExtractor` are compiled **for TheTaaJ**, with the cross compiler.
2. offlineasm **reads** them as files; it never runs them. `offlineasm/offsets.rb` finds the offsets in the binary by magic numbers.
3. `asm.rb` writes `LLIntAssembly.h` for the backend CMake chooses from the target CPU: `X86_64` or `ARM64` (`JavaScriptCore/CMakeLists.txt:306-313`; `ARM64E` only for Apple's arm64e).
4. `llint/LowLevelInterpreter.cpp` compiles it as inline assembly.

So the cross build needs nothing of TheTaaJ at run time. Each machine's build has its own extractors and its own `LLIntAssembly.h`.

**The CMake toolchain file**, written by `tools/build-jsc.sh` into its build directory as the Qt port's is (`tools/build-qt.sh`):

- `CMAKE_SYSTEM_NAME TheTaaJ` and `CMAKE_SYSTEM_PROCESSOR` x86_64 or aarch64, with `ports/qt/cmake` on `CMAKE_MODULE_PATH` for `Platform/TheTaaJ.cmake` (static only, `UNIX`).
- `clang` and `clang++`. The C flags are the Makefile's plain `TAAJ_CFLAGS` with `-D__TAAJ__`. The C++ flags are plain `TAAJ_CXXFLAGS`, which bring libc++'s and libc's headers and `-D__TAAJ__`. Both carry the file prefix maps.
- The executable is linked with `ld.lld` and `TAAJ_CXX_LDFLAGS` (user/cxx.ld): the objects, then `--start-group` with the libraries, `libc++.a` and `libc.a`, then `--end-group`.
- `llvm-ar` and `llvm-ranlib`.
- Nothing of the host's is found: `CMAKE_FIND_ROOT_PATH` is a directory that does not exist, and the ICU port's directory is passed with `ICU_ROOT` and the find modes `ONLY` for libraries, headers and packages, `NEVER` for programs.
- CMake runs under `port_cmake`, so the host's CFLAGS and the rest stay out.

**`tools/build-jsc.sh ARCH OUT CFLAGS LDFLAGS LIBC_A`**, called by the Makefile's `webkit-port` template with `c++` and the ICU port as a prerequisite, so `make jsc64` and `make jsc-aarch64` build it. It:

1. extracts `Source/{WTF,bmalloc,JavaScriptCore,cmake,CMakeLists.txt,ThirdParty/unifdef,ThirdParty/gtest}`, `CMakeLists.txt` and `Tools/Scripts` from the checked tarball into `OUT/src`, once;
2. applies `ports/webkit/webkit.patch` (the patch phase 4 extends; `ports/webkit/UPSTREAM` records the release, the hash, the licences and every hunk's reason);
3. configures with the toolchain file and the options of §1;
4. builds `ninja jsc`, with the parallelism of decision 3, worked out right before the build step:
   - `-j4` under `systemd-run --user --scope -p MemoryMax=12G` only if `pgrep -c qemu-system` is 0 then;
   - otherwise `-j2`;
   - always `nice`;
5. puts `OUT/jsc` (stripped), the test program (§7) and the test data there;
6. writes a stamp (the compiler, the flags, the patch's hash, libc.a's time) so a change rebuilds.

The build tree is one per machine, under `build/jsc/ARCH`. Trial trees are deleted.

**A host `jsc` for the speed comparison** (`tools/build-jsc.sh host OUT`): the same source, the same patch and the same options, built for Linux x86-64 with the host's clang. CMake's own Linux platform gives LLInt, JIT off, libpas with Gigacage and Wasm off. Only the system differs.

## 7. The boot test

`ports/jsc/jsc-test.c` is a C driver on the port test harness (`tools/port-test.h`, `tools/port-boot-test.sh`, `with programs`). It starts `jsc` once per test with `posix_spawn`, with:

- each test's arguments;
- an environment holding only `TAAJ_ICU_DATA` and `TZ=UTC`;
- a time limit per test, after which the test is killed and counted a failure.

It checks each test's exit status and output. **ICU's data** is the ICU port's `icudt79l.dat` on the test disk. `jsc.cpp`'s `OS(TAAJ)` start maps it read-only and gives it to ICU exactly as `ports/icu/UPSTREAM` says (the four calls, before any other ICU call), from `TAAJ_ICU_DATA` or, without it, `/share/icu/icudt79l.dat`.

**What runs, on x86_64 then aarch64, with identical counts:**

1. **Our own scripts** (`ports/jsc/tests/*.js`), each printing known answers the driver compares:
   - the language: classes, closures, generators, destructuring, Proxy, Reflect, BigInt, labelled loops, exceptions and stack depth (a deep recursion must end in a RangeError, not a crash: the stack bounds of §2);
   - Date and Intl on ICU: formatting in several locales, time zones, collation, plural rules, segmenters, `toLocaleString`;
   - RegExp on Yarr's interpreter: lookbehind, named groups, the `v` and `u` flags, a catastrophic pattern ended by the time limit;
   - typed arrays and ArrayBuffer (the Gigacage's primitive heap), including resizable buffers and large allocations;
   - Promise, async functions, async iteration and the microtask order;
   - **GC stress.** `--collectContinuously=true` with concurrent GC and several `$262.agent` threads, each allocating and keeping object graphs, so the mutator is suspended thousands of times. Each script checks its results after the collections: a root the scan missed shows as a wrong value or a crash.
   - **§3's register copy, with tests that can fail:** `ports/jsc/suspend-test.cpp`, a C++ program on WTF alone (libWTF.a and libpas from the same build), also run on the host build.
     - **The copy itself, deterministically.** A WTF thread blocks SIGUSR1, and the main thread calls `suspend` on it, which sends the signal (kept pending for the thread) and waits on WTF's semaphore. The thread takes that pending signal with `sigtimedwait`, so it never runs. It then calls WTF's handler (its address read back with `sigaction`) through a small assembly trampoline, which loads a distinct magic value into every callee-saved register just before the call, with no libc frame in between. The handler sees itself targeted and not yet suspended, records its `PlatformRegisters`, posts and waits in `sigsuspend`. The trampoline records its stack pointer at the call. The main thread's `suspend` returns; every magic value must be in the copy `getRegisters` gives or in the handler's own frame (from the stack pointer it recorded up to the trampoline's), and at least half of them in the copy. Its `resume` then ends the handler as usual. Built with the copy removed, this fails at once; this was shown once in a boot (the host has the kernel's full context, not the copy, so this case runs on TheTaaJ only).
       The trampoline restores the callee-saved registers it set and calls with the stack 16-byte aligned. `sigsuspend` puts back the thread's earlier mask, so SIGUSR1 stays blocked on that thread afterwards: it is used for nothing else.
     - **The real paths.** A WTF thread keeps a distinct magic value live in every callee-saved register (inline assembly, around each wait) while the main thread suspends it 10,000 times in each of three ways, reads `getRegisters`, copies the stack as `MachineStackMarker` does, checks and resumes. Every magic value must be found **in the copied registers or in the copied stack range**: a libc frame between the interrupted code and the handler may have moved a value to the stack.
       - **synchronous:** the thread blocks SIGUSR1, and the main thread calls `suspend`, which sends it and waits. The thread polls `sigpending()` until SIGUSR1 is pending for it, sets its "unblocking" flag, unblocks, and clears the flag, so libc runs the handler itself inside the unblock;
       - **deferred:** the thread loops on `malloc` and `free` (libc's heap lock), so signals are kept and run by `__taaj_signal_run_waiting`;
       - **kernel-delivered:** a plain loop.

       The test wraps WTF's handler: it reads the action back with `sigaction` after WTF set it up, and installs its own, which calls WTF's. The wrapper records each entry's path. A non-NULL context means the kernel delivered it. A NULL context while the thread's "unblocking" flag is set means synchronous. A NULL context otherwise means deferred. Each path must be seen at least 100 times over the three runs (which run takes which is the scheduler's: a signal the kernel gives another thread is handed on and runs deferred, as most of the plain loop's did emulated on AArch64), and the whole run must take no more than the time the test pins, which gives §3's cost too.
2. **A first slice of JSC's stress tests** (`JSTests/stress`, from WebKit's git at the tag `wpewebkit-2.54.6`, the same source as the tarball). Only the tests whose `//@` lines run them with the default options or `--useDollarVM`, with no JIT-only options, and which WebKit's own runner would run without a JIT. The slice is listed by a host script (`ports/jsc/select-tests.py`) into a manifest with each test's arguments and expected result. The counts passed, failed and skipped are pinned in the test; a failure expected on Linux too is listed with its reason.
3. **A first slice of test262** (`JSTests/test262`, WebKit's own copy with `expectations.yaml`): `built-ins/{Array,Promise,RegExp,TypedArray,Date}`, `language/expressions` and `intl402/DateTimeFormat`. The host script prepends the harness (`assert.js`, `sta.js`, `doneprintHandle.js` for async, the `includes:`), marks strict, module, raw and negative tests, and drops those WebKit's expectations skip. Counts are pinned as above, against the host jsc's counts on the same files.
4. **Threads** (§5): the driver starts `jsc` with `TAAJ_JSC_THREADS=1`, and `jsc`'s `OS(TAAJ)` start registers an exit handler that prints `jsc-threads-peak N` from libc's `taaj_threads_peak()`. The driver fails any run whose N passes 32, or that prints none.
5. **LLInt's speed:** SunSpider, LongSpider and the Octane 1 subset that runs in a shell (from WebKit's `PerformanceTests`), each run three times. The second and third runs are measured (a new VM's first touch is slow: the project's perf note). The same runs go on the host jsc natively. x86-64 is measured under KVM with `TAAJ_CPU=host`. AArch64 is emulated and its times are reported, not compared. Also GCs per second with concurrent GC on and off (§3's cost).

The times and pass counts go into the journal and into `docs/design/webkit.md` §9 as the measurement decision 1 asked for.

## 8. What is not done in phase 3

- WebAssembly, the sampling profiler, the remote inspector, JSC's GLib API.
- A libc call for the process's memory footprint (§2).
- A kernel thread-suspend call (§3's fallback).
- The two ABI extensions (MEMORY_RESERVE's alignment bits, MEMORY_PROTECT's FROZEN bit) are reserved with MaK-WSL through the coordinator before the kernel commit.
- The thread limit itself (the user's decision).
- WPE's GLib sources of WTF (phase 4).

## 9. What was built and measured (2027-01-01)

Built as designed, with these differences found while building:

- **libpas's 16-byte atomics** (a pointer pair) are calls into a libatomic unless x86-64 code is built with `-mcx16` (CMPXCHG16B, on every x86-64 CPU TheTaaJ runs on, QEMU's default model too). CMake's check had found the host GCC's libatomic, and the first jsc linked it. tools/build-jsc.sh now builds with `-mcx16` on x86-64, links with an empty sysroot so no host library can be found, and fails if CMake still wants a libatomic. ARM64's LDAXP/STLXP need nothing.
- **LLInt's opcode labels** are defined for TheTaaJ too: the ELF `.size` directives name them (else LLVM's assembler stops: "Size expression must be absolute").
- **ARM64Assembler's cacheFlush** has a TheTaaJ arm (`__builtin___clear_cache`), needed to compile though no JIT is built.
- **§3's copy:** the handler's prologue sets the frame pointer and the stack protector's guard address (rbp and r15 on x86-64) before the copy, after pushing the interrupted values in its frame. suspend-test finds 4 of 6 x86-64 registers in the copy and the other 2 in the handler's frame, which the collector scans.
- **madvise(MADV_DONTNEED) across two mmaps** (asked by the security review): the kernel discards one reservation at a time, and Linux's madvise crosses mappings. It cannot matter: the kernel keeps an unmapped guard page after every region (`regions.rs`, `fit`), so no two reservations touch and libpas never holds one run of pages made by two. Nothing was changed.
- **GC markers** are held to 4 when asked for by an option or `JSC_numberOfGCMarkers` too, not only by default.
- **ICU's data file** must be a regular file of at least a page. ICU checks its header, not its table of contents, so the file is trusted: a Web process takes only the system's path.
- **Two test262 results differ from the host's** for a reason outside TheTaaJ: ICU 79 formats a plain date before the Gregorian change JSC sets as Julian, and the host's ICU 78 did not (`ports/jsc/differences.txt`).

**The boot test** (x86-64 under KVM, `TAAJ_CPU=host`; AArch64 emulated): our scripts, gc-stress three times, suspend-test, the stress slice (300 of 300 pass), the test262 slice (624 pass, 6 fail as expected: 4 as on the host, 2 the ICU difference), thread peak 23 of the 32 budgeted: 998 checks. AArch64 gives the same counts, thread peak 22, 975 checks (LongSpider is not run emulated).

**Thread suspension** (suspend-test, 10 000 suspensions each, KVM): synchronous 27 µs, deferred 101 µs, kernel-delivered 97 µs each, against 38 µs for Linux's kernel path on the host. Under TCG the kernel path took 2.7 ms on x86-64; AArch64 (TCG) 187, 937 and 190 µs, with most of the plain loop's signals handed on and run deferred (§7).

**LLInt's speed** against the host's jsc built with the same options (Linux, glibc, the same machine; runs 2 and 3 of three, one file per jsc):

| Suite | Host | TheTaaJ | Ratio |
|---|---|---|---|
| SunSpider 1.0.2 (26 files) | 211 ms | 227 ms | 1.08 |
| V8 v6 (7 files) | 1562 ms | 1705 ms | 1.09 |
| LongSpider (23 files) | 54.0 s | 57.1 s | 1.06 |

AArch64, emulated, reported only: SunSpider 4.5 s, V8 v6 35.5 s. The slowest files against the host are string-unpack-code (1.37), string-base64 (1.27) and crypto-sha1 (1.26).

**Mapping records** (for MaK-WSL's per-process cap, mail 671), counted by a temporary kernel print at each exit, never committed, over the boot test's 994 jsc runs: at most 39 records at once (gc-stress: six agents' thread stacks), typically 17 to 18; counting each reservation's runs of changed access, at most 40. The program's image has 1 frozen range. The count does not say which record is which; a thread's stack is one each, and the Gigacage and the structure heap are one reservation each. A decommit (MEMORY_DISCARD) adds none. suspend-test peaks at 11. So a cap in the hundreds leaves jsc room; nothing here comes near thousands.

Not measured yet: GCs per second with concurrent collection on and off (§7's item 5).
