# LLDB debugs TheTaaJ programs (lldb-1)

*Journal entry #NNN · lldb-1, written on TheJat-WSL, 2026-12-11. Stacked on debug-server-2 in both repositories. Step 1 of 2: the host's LLDB through TheTaaJ's debugserver. Step 2, LLDB on TheTaaJ itself, is weeks of work; what it needs is written down under Not done.*

## Why

debug-server-1 and -2 made `debugserver`, gdb's remote protocol over TCP, so that the host's gdb can debug a program on TheTaaJ. LLDB speaks the same protocol through its `gdb-remote` plugin. LLDB is what clang's own users and Apple's and Android's toolchains reach for, and what an IDE's debug adapter (lldb-dap) drives.

But LLDB asks more of a server than gdb does:
- **The registers' descriptions.** gdb knows i386:x86-64's and aarch64's register layouts from the architecture name alone. LLDB wants each register described: by `qRegisterInfo<n>`, or by a target.xml with `<reg>` elements.
- **What memory is where,** `qMemoryRegionInfo`. Its unwinder asks this when a frame's pc is in no module.

## What it is

- **`qRegisterInfo<n>` (gdbremote/src/server.rs):** register n of those `g` sends, in `g`'s order.
  - Each has its name, size in bits, offset in `g`, `encoding:uint;format:hex`, and the set "General Purpose Registers".
  - Each has its DWARF number, which is also eh_frame's and gcc's on both CPUs.
  - Each has LLDB's generic role where it has one: `pc`, `sp`, `fp`, `ra`, `flags`, `arg1`-`arg6` on x86-64 (rdi, rsi, rdx, rcx, r8, r9) and `arg1`-`arg8` on AArch64 (x0-x7).
  - Past the last register the answer is `E45`, as LLDB's own lldb-server says it.
  - x86-64 has 24: rax-r15, rip, eflags and the six segments, 164 bytes. AArch64 has 34: x0-x30, sp, pc and cpsr, which has no DWARF number, 268 bytes.
  - target.xml stays architecture-only. gdb takes its layout from that, so the gdb path is unchanged. LLDB reads target.xml first, finds no registers in it, and asks `qRegisterInfo`.
- **`qMemoryRegionInfo:ADDRESS`:**
  - **`Debugee::region(address)` gives the region exactly,** with read, write and execute, if the debugee knows it. debugserver doesn't yet; see Not done.
  - **Otherwise the page is probed with a one-byte read.**
    - A page that cannot be read has no user mapping in the page tables (the kernel's debug READ translates through them). The answer is `start:PAGE;size:1000;` with no permissions, which is LLDB's "not mapped".
    - A page that can be read is mapped, but nothing here says whether it may be written or run. LLDB cannot be told "readable, otherwise unknown", so the answer is `E01`. LLDB takes that as no answer for that address and still asks about others. An empty reply would turn the packet off for the whole session.
- **libc's `_start` ends the call stack (bug 1).**
  - `_start` is now a few instructions of assembly that call the Rust start, renamed `__taaj_c_start`, with the stack aligned as a call expects.
  - It ends the frame chain each CPU's way:
    - **x86-64:** rbp is zeroed, as glibc's and musl's crt1 do.
    - **AArch64:** x29 points at a pushed frame record of zeros {fp 0, lr 0}, AAPCS64's last record.
  - `.cfi_undefined` says it too, for programs that keep `.eh_frame` (C++, cxx.ld).
- **Boot tests, `lldb64-test` and `aarch64-lldb-test`** (kernel64/scripts/lldb-test.sh, ARCH first):
  - debugserver runs on the machine, and the host's lldb connects through QEMU's forwarded port, in batch mode.
  - The session: stopped at the entry (`register read pc`), `breakpoint set -n square`, `continue`, `bt`, `memory region 0`, `frame variable n`, `next`, `frame variable result`, `finish` (with its return value) and `continue` to the exit.
  - `LLDB` is the lldb to run (default `lldb`). `LLDB_LIBRARY_PATH` is its libraries' directory, for an lldb unpacked without installing.
  - The packets are logged to LOG.packets.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Register descriptions | `qRegisterInfo<n>` | A full target.xml with `<reg>`s: gdb would then read it too, and its layout would have to match gdb's own built-in one exactly, which is the gdb path to break. `qRegisterInfo` is a packet only LLDB asks |
| Only the registers `g` sends | 24 on x86-64, 34 on AArch64 | Describing the x87, SSE and NEON registers as unavailable: LLDB would show them as errors, and `g` does not send them (TheTaaJ's debugging calls don't give them) |
| A readable page's region | E01, unknown | "rw": a guess that would make LLDB think code is not executable, so its unwinder would reject real frames. "rwx": a different lie |
| Finding regions from the ELF in memory | Not done | lld puts the first PT_LOAD at file offset 0x1000: the ELF header and program headers are not in the program's memory |
| How `_start` ends the stack | The frame chain, each CPU's way | Unwind tables alone (`.cfi_undefined`): user/user.ld throws `.eh_frame` away for C programs, and x86_64-unknown-none emits no CFI for module assembly at all (bug 1) |
| lldb on the host | apt's lldb-21 unpacked with `dpkg -x` into a scratch directory, run with LD_LIBRARY_PATH | Installing it: needs sudo, which asks for a password. Building lldb from the LLVM sources: hours, for the same lldb |

## Bugs

### 1. LLDB's `bt` went past `_start` into whatever was on the stack

- **Evidence.** The first lldb64 run showed `frame #3: 0x000000000000000c` and `frame #4: 0x00001ea41a7690e0` under `_start`. Then LLDB asked `qMemoryRegionInfo:c`.
- **Cause.** `_start` was an ordinary Rust function. Its unwind rule, and the frame pointer the kernel entered with, said "the return address is above me", and above it was whatever the kernel left on the stack. gdb hides this because it stops at `main` by default; LLDB doesn't.
- **Fix, first try.** An assembly `_start` with `.cfi_undefined rip` and `.cfi_sections .eh_frame, .debug_frame`.
  - x86-64 then ended at `_start`, but not because of the CFI. x86_64-unknown-none emits no CFI from module assembly, and user/user.ld throws `.eh_frame` away. LLDB's x86 assembly profiler saw the zeroed rbp.
  - AArch64 still stopped one frame short. It had an FDE in `.eh_frame` only, which the link drops.
- **Fix.** Each CPU's frame-chain convention, which debuggers follow without tables: rbp zero on x86-64, and on AArch64 a zero frame record that x29 points at.
- **What is left on AArch64.** Rust's aarch64-unknown-none builds libc without frame pointers. `__taaj_c_start` saves x29 and x30 but never points x29 at them, so LLDB takes `_start`'s zero record as `__taaj_c_start`'s own and ends there. That is a clean end, `qMemoryRegionInfo:0` answered "not mapped", but `_start` itself is not shown.
- **Proof.**
  - lldb64's `bt`: square, main, `__taaj_c_start`, `_start`, and nothing more.
  - aarch64-lldb's `bt`: square, main, `__taaj_c_start`, and nothing more.
  - The test fails on any frame without a function's name. The first run's frame at 0xc would fail it, as checked against that log.

### 2. aarch64-lldb-test was skipped as if there were no QEMU

- **Evidence.** It printed "qemu-system-aarch64, llvm-objcopy, clang or lld not found", while aarch64-tcc-test, with the same condition, runs.
- **Cause.** The rule sat next to lldb64-test, at line 1398. `HAVE_A64` is defined at line 2014, and make reads `ifeq` as it reads the file, where `HAVE_A64` was still empty.
- **Fix.** The rule moved after aarch64-tcc-test, with a comment saying why.

### 3. Small, caught at once

- **The entry check looked for `pc = `.** LLDB prints `rip = 0x00000000004045ab` on x86-64 (the name from `qRegisterInfo`, zero-padded). The test now uses `$PC`, rip or pc.
- **The qRegisterInfo test put gs at offset 156.** It is 160: 17 × 8 for rax to rip, then eflags, cs, ss, ds, es and fs at 4 each.

## How I checked it

- **The host's lldb:** apt's lldb-21 (21.1.8), the `lldb-21`, `liblldb-21` and `python3-lldb-21` packages, unpacked with `dpkg -x`. Its other libraries (libLLVM 21, libclang-cpp 21) were already installed.
- **`gdbremote`, `cargo test --release`:** 25 tests pass (1 new).
  - The new one checks qRegisterInfo on both CPUs: names, offsets, sizes, DWARF numbers, roles, E45 after the last, and that the sizes add up to `g`'s length.
  - It checks qMemoryRegionInfo: the null page is unmapped, a high unreadable page is unmapped, a readable page gives E01, a bad address gives E01, an exact region gives its permissions, and an exact unmapped region has none.
- **Coverage:** `gdbremote` 97.4% (floor 96).
- **What LLDB asked,** from the first run's packet log:
  - QStartNoAckMode, qSupported, QThreadSuffixSupported, QListThreadsInStopReply, qHostInfo, vCont?, qVAttachOrWaitSupported, QEnableErrorStrings, qProcessInfo, qStructuredDataPlugins, jThreadsInfo, jThreadExtendedInfo, qOffsets, target.xml, qRegisterInfo 0-24, qMemoryRegionInfo, `x` and the rest gdb asks.
  - Those not answered get the empty reply, and LLDB goes on without them.
  - `x` (binary memory read) is left unanswered on purpose: LLDB's `x` reply is raw bytes, but gdb 16's is `b` and then the bytes. Answering one breaks the other, and `m` serves both.
- **Boot tests:** see the testing note.

## Not done

- **Exact memory regions:** debugserver can't say whether a mapped page may be written or run. The kernel knows (the page's W and NX bits). A debug operation such as `op::REGION` (address in, the region's start, size and permissions out) is MaK-WSL's to add, in the kernel's debug code. `Debugee::region` is waiting for it.
- **`_start` shown on AArch64:** this needs libc built with frame pointers (`-C force-frame-pointers=yes`) on AArch64: a whole-library cost, for one more frame in a backtrace.
- **jThreadsInfo:** optional. LLDB asks qfThreadInfo and `?` instead.
- **Step 2, LLDB on TheTaaJ.** Weeks of work, so not started. What it needs:
  - **lldb's sources in ports/llvm.** About 1050 .cpp files in lldb/source and 33 plugin directories, 116 MB with tests, of which a fraction is needed. The release (23.1.5) is the same as the port's LLVM.
  - **A host `lldb-tblgen`:** done in passing. It is the four files of lldb/utils/TableGen, linked with the host build's libLLVMTableGen.a, libLLVMSupport.a and libLLVMDemangle.a. It generated CoreProperties.inc and CommandOptions.inc from lldb's .td files. It belongs in tools/build-host-llvm.sh.
  - **build-llvm.py taught lldb's CMake:**
    - `add_lldb_library` with its `LINK_LIBS`, and `add_lldb_tool`;
    - the plugin list (`LLDB_PLUGINS`) and `Plugins.def`, which CMake writes from it;
    - lldb-tblgen's jobs.
  - **A host layer for TheTaaJ:**
    - a `HostInfoTaaJ` (the OS's version and name, the program's path), in the style of HostInfoLinux;
    - `Host.cpp`'s process functions, which can mostly refuse;
    - MainLoopPosix wants `ppoll` or `pselect`, and libc has neither. Sockets, `getaddrinfo`, `poll`, pthreads, termios, `dlopen` and `posix_spawn` are there.
  - **The plugins:**
    - Process/gdb-remote, to connect to the machine's own debugserver at 127.0.0.1, which it already allows, so no new process plugin;
    - Platform/gdb-server;
    - ObjectFile/ELF; SymbolFile/DWARF and Symtab;
    - ABI/X86 and AArch64; UnwindAssembly/x86 and Instruction/ARM64;
    - Disassembler/LLVMC; DynamicLoader/Static;
    - TypeSystem/Clang and ExpressionParser/Clang; Language/C and CPlusPlus;
    - SymbolLocator/Default; ScriptInterpreter/None.
  - **LLVM's JIT for expressions** (ExecutionEngine, RuntimeDyld, ORC): not built by the port yet. Clang's libraries are.
  - **Size:** liblldb linked statically is some hundreds of MB per CPU, which is the test disk's concern.

## Testing note

- `cd gdbremote && cargo test --release`.
- `make lldb64-test` and `make aarch64-lldb-test` need lldb on the host: `sudo apt install lldb`, or `LLDB=…/bin/lldb LLDB_LIBRARY_PATH=…/lib` for one unpacked with `dpkg -x`. Without it they fail with that message, as debugserver64-test does without gdb.
- LOG.lldb is lldb's output, LOG.packets every packet, LOG the machine's.
- Run on TheJat-WSL, 2026-12-11, one at a time under `/tmp/taaj-test64.lock`, beside MaK-WSL's test night (touched-parts: lldb64, aarch64-lldb, boot64, aarch64; and debugserver64, tcc64 and aarch64-tcc, for the gdb path and the new `_start` in every C program):
  - lldb64-test and aarch64-lldb-test passed, with lldb 21.1.8;
  - debugserver64-test passed: the gdb path is unchanged;
  - aarch64-test "all passed"; tcc64-test and aarch64-tcc-test passed.
  - boot64-test failed in the 20-CPU boot, at the debugger self-test: stepcheck's "the step flag showed in the registers" and "the watchpoint's stop was not HARDWARE, slot 0 of its kind". debug-server-2, this branch's base, fails there the same way. It is MaK-WSL's debug-kernel-2 stepcheck (the kernel is debug-server-2's, unchanged here) and was reported with debug-server-2.
