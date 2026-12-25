# jit-1: code made at run time - one-way read-and-run pages behind a jit handle (the user's option A)

*Journal entry · TheJat-WSL, 2026-12-25. TheKernel: abi (access::READ_EXECUTE, MEMORY_PROTECT's fourth argument), kernel64's protections.rs, paging.rs, process.rs (the protect path only), ipc.rs (Object::Jit), main.rs, syscall.rs, mm.rs, arch/x86_64/mod.rs (a self-test page), scripts/jit-test.sh. TheTaaJ: servicefile (the jit name, its manifest check, tests), init, init.conf, shell.service, the shell's USER_NAMES, user/src/lib.rs, libc (memory.rs, mmap.c, sys/mman.h), libc/programs/jitcheck.c and jitdeny.c, user/manifests/jitcheck.manifest, the Makefile (jit64-test, aarch64-jit-test).*

## Step 0: what was there

- No item row of its own: the decision is K230's (era-19), MaK-WSL's `k230-vulkan-1` (fa4b833ce, unmerged), whose journal set out the JIT door - A (one-way code pages behind a handle), B (two mappings), C (images linked by imaged) - and recommended A. The user chose A on 2026-12-25 ("Yes, (A), build it"), and that this lane builds the kernel and libc half.
- No branch with JIT, W^X or a jit handle (`git branch -r | grep -i jit`: none). docs/gl.md and docs/browser.md left "the W^X question" open.
- Before this: libc's mmap and mprotect refused PROT_EXEC (EACCES); MEMORY_PROTECT had no execute access; code entered a running process only through PROCESS_MAP_IMAGE (shlib-8). ELF loading already refused W+X segments (elf.rs). The lldb JIT (k262-4) uses the debug handle's ALLOCATE/FREE, a separate path: untouched here.
- The model for the handle: shlib-8's linker handle (Object::Linker, offered to init, served to imaged only) and K245's `system.debug` (init serves it; the shell gives it to a manifest that names it).
- No new system call number: MEMORY_PROTECT (43) gained an access value (3) and a fourth argument. (108-110 are other lanes'; none is used.)

## The rule, as built

1. **Who.** The kernel offers init a jit handle (`Object::Jit`, message "jit", DUPLICATE|TRANSFER), as it offers the linker handle. init serves it as "jit" (`serves jit jit none if jit`, a new fact "jit"). The shell's namespace has it (shell.service `uses jit`), and so does a user's session (login.rs's USER_NAMES); the shell gives it to a program only if the program's manifest says `uses jit`. servicefile refuses `uses jit from OTHER` and `uses OTHER from jit` (jit only under its own name), and a test (`who_may_make_code_says_so`) lists the manifests that say `uses jit` - today only jitcheck - and checks that no service is granted it and none but the shell uses it.
2. **What.** `memory_protect(start, length, access, jit)`: `access::READ_EXECUTE` (3) is refused with AccessDenied unless `jit` names the caller's jit handle (`ipc::holds_jit`); `jit` is read for nothing else. Only reserved memory (MEMORY_RESERVE: a private anonymous mapping of the process's own) - a memory object's mapping (a file's, a shared object, a paged object), a late image or anything else is BadAddress, as for every MEMORY_PROTECT.
3. **From where.** Only from read or read-and-write (`Protections::check`: NotReadable for a page with no access).
4. **One way.** A page that became code stays code: any other access asked for a range that holds one is AccessDenied (`Refused::CodeStaysCode`) - not only writable, but read-only and none too, since from read-only it could be made writable again. Only unmapping the reservation ends it. Reserved memory is never shared or aliased, so it cannot be mapped writable elsewhere.
5. **Never W and X at once, on any CPU.** RW to RX is one call (what LLVM's SectionMemoryManager does) and is done in two steps under one walk mark (faults in the range, another MEMORY_PROTECT of it and its unmapping wait): step 1, every touched page remapped read-only and `tlb::shootdown` - from then no CPU, not even through an old TLB entry, can write; then the instruction caches; step 2, the pages remapped read-and-run (`Access::page_flags`: USER without NO_EXECUTE, never WRITABLE) and a second shootdown, so no CPU keeps an old no-execute entry (a fetch fault never goes through `fault_in`: it would be a SIGSEGV). Chosen over "the program makes them read-only first" because LLVM, V8 and every OpenBSD-ready JIT call mprotect(RX) on RW memory directly; the kernel's two steps keep the invariant without asking the program.
6. **The instruction caches.** AArch64: each page's lines cleaned to the point of unification through the direct map (DC CVAU) and every CPU's instruction cache dropped (IC IALLUIS, DSB, ISB) - `mmu::code_written`, page by page, before the page is mapped to run. RISC-V: `fence.i` here and on every other hart (the SBI's, `code_written`), once, after step 1 and before step 2. LoongArch: `ibar`, once (one CPU in step 1 of the port). x86: coherent, nothing.
7. **Untouched pages.** A page never touched when it is made code is zeros and stays not runnable: only pages present at the change are remapped runnable (and the shared zero page, a page read but never written, stays read-only and not runnable). A read of such a page later fills the zero page as before; a jump there faults. So only what the program wrote becomes code, and the fault path (other lanes') is not changed.
8. **W^X in paging.rs, every format.** `Format::user_writable_and_executable(entry)` reads each CPU's own bits - x86_64 and LA57 (USER, WRITABLE, NX clear; skipped on a PC without NX, where no entry can say "not executable": `set_x86_no_execute`, from mm.rs), AArch64 (AP[1] user, AP[2] clear, UXN clear), Sv39/48/57 (U, W, X), LoongArch (PLV 3, D, NX clear). `PageTables::map` refuses such an entry before any table is made (`MapError::WritableAndExecutable`), and `split` refuses a big page that would give such small ones. Formats of the other lanes' ports (i686's PAE, armv7, s390x, mips, sparc) are not in paging.rs on main: their lanes add their arm to this one function. The one kernel map that asked for USER|WRITABLE without NX - x86's SMEP self-test page - is now read-only (it is written through the direct map).
9. **libc.** mmap and mprotect pass PROT_EXEC to the kernel (`__taaj_protect_code`) only if the program holds the jit handle - asked of the registry as "jit" at the first PROT_EXEC and kept (`jit_handle`, `__taaj_has_jit`); else EACCES as before. PROT_WRITE|PROT_EXEC is always EACCES. mmap's PROT_EXEC only for MAP_PRIVATE|MAP_ANONYMOUS; mprotect's PROT_EXEC refused (EACCES) on any mapping mmap made of a file (its copy or its object) or a shared object, allowed on anonymous mappings and on memory no mmap made (malloc's, a thread's stack: the kernel decides). The kernel's AccessDenied is now EACCES (mprotect to W of a code page). `__clear_cache` stays empty: the kernel did it.

## The API, for K230 (llvmpipe, lavapipe) and the browser

- The program's manifest: `uses jit`.
- Nothing else: LLVM's SectionMemoryManager as it is - mmap(PROT_READ|PROT_WRITE, MAP_PRIVATE|MAP_ANONYMOUS), write, mprotect(PROT_READ|PROT_EXEC). `sys::Memory::InvalidateInstructionCache`/`__clear_cache` may stay no-ops.
- Code pages are final: free them with munmap of the whole mapping (LLVM's releaseMappedMemory). A JIT that wants to patch code in place (RX to RW and back) will get EACCES - LLVM's MCJIT/ORC with SectionMemoryManager do not; V8 and SpiderMonkey must run in their W^X mode with fresh pages.
- In Rust: `taaj::memory_protect_code(start, length, jit)`.

## Bugs

1. **The paging tests mapped program pages writable and executable.**
   - **Evidence:** with the W^X check, seven paging tests failed: "called `Result::unwrap()` on an `Err` value: WritableAndExecutable" (processes_share_the_kernel_half..., big_pages_split_and_go_*, five_level_kernels_are_shared_with_processes, ...).
   - **Cause:** their fixtures' user pages were `USER | WRITABLE | OWNED`, without NO_EXECUTE - a combination no real map path asks for.
   - **Fix:** NO_EXECUTE added to those fixtures.
   - **Proof:** kernel64's 774 host tests pass.
2. **x86's SMEP self-test mapped its user page writable and executable.**
   - **Evidence:** arch/x86_64/mod.rs's `user_page` maps `PRESENT | WRITABLE | USER` and `.expect("mapping it")` - with the check it would panic in the fault self-test.
   - **Cause:** WRITABLE was never needed: the page is filled through the direct map.
   - **Fix:** `PRESENT | USER`.
   - **Proof:** builds; fault64-test not run here (see Tests).

3. **boot64-test's list of the shell's names did not have jit.**
   - **Evidence:** the first boot64-test on this branch: `FAIL: no output matching "^keys display init system ... power.watch imaged files.unlock files.slots windows.sessions\s*$"` - the shell now lists `imaged jit files.unlock`.
   - **Cause:** EXPECT_NAMES in the Makefile spells the shell's namespace exactly.
   - **Fix:** jit added there.
   - **Proof:** boot64-test passed on the rerun; aarch64-test (the same list) passed.

## Tests

- Host: kernel64 `cargo test --lib` 774 passed (3 ignored) (new: protections' `code_is_one_way`, `any_in_sees_gaps_and_pieces`, `only_code_runs_and_code_is_never_written`, the access numbers; paging's `no_format_maps_a_page_writable_and_executable`, `the_check_reads_each_formats_bits`, `a_split_keeps_w_xor_x` for all seven formats); kernel/abi 103; servicefile `cargo test --release` 54 + 6 (manifest's jit rule, `uses_jit`, `who_may_make_code_says_so`).
- Hand mutants, host (16 of 16 killed): check's one-way dropped, RX->R allowed, from-none allowed; any_in's gaps, its tail; page_flags code writable, data runnable; allows() code writable; W^X x86 NX ignored, AArch64 AP[2] ignored, RISC-V U not asked, LoongArch any PLV; map's check gone; split's check gone; servicefile's from-rule gone, uses_jit yes to any.
- Hand mutants, booted (jit64-test, 6 of 6 killed): B1 the kernel's jit-handle check gone - jitdeny: "handle 0: the kernel answered 0", "code ran without the jit handle"; B2 the record's rule not asked in protect_memory - jitcheck: code made writable, read-only, none; B3 code pages remapped not runnable - "did not return 42", "did not return 7"; B4 libc's mprotect lets PROT_WRITE|PROT_EXEC through - RWX accepted (and the page turned code); B5 libc's mprotect anonymous-only check gone - a file's mappings ENOMEM, not EACCES; B6 libc's mmap anonymous-only check gone - MAP_SHARED and a file mapped to run.
- Not catchable by a QEMU boot: step 1 (RW to R before RX) and the instruction cache maintenance - TCG keeps instruction fetches coherent with stores and runs one CPU's view at a time. They are the invariant's and the real hardware's; argued above, not measured.
- Boots: `make jit64-test` and `make aarch64-jit-test` - jitcheck (31 checks: 42 and 7 run, one way, a write faults, RWX refused by mprotect and mmap, MAP_SHARED and a file's mappings refused, the kernel past libc refuses a file's mapping with every handle below 256, data and untouched code pages fault) and jitdeny (8 checks: every PROT_EXEC EACCES, the kernel past libc refuses every handle number below 256, nothing runs). Both pass; and on the final tree: `quickboot64-test`, `boot64-test`, `aarch64-test`, `riscv64-test` (the kernel built for RISC-V with the new paths), `imaged64-test` pass. lldb64-native-test not run (it needs LLVM built for TheTaaJ, hours): the debugger's JIT uses DEBUG ALLOCATE/FREE, not MEMORY_PROTECT, and no code of that path changed.

## The goals

The rule "code only from files imaged checked" stays true for every program not given the handle; a program that says `uses jit` gets what OpenBSD's and PaX's MPROTECT give a JIT: W^X per page at every moment, no going back. llvmpipe, lavapipe and a JavaScript JIT can now run unchanged.

## Testing note

Automated: `make jit64-test`, `make aarch64-jit-test` (new, in TEST64_PARTS), and the host tests (`make kernel64-test`, servicefile's). By hand, on real AArch64 or RISC-V hardware: a JIT's code run on another CPU right after mprotect (the instruction cache maintenance QEMU cannot show).
