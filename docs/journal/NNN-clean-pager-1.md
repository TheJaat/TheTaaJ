# clean-pager-1: a clean paged object is a right - only the file services make one, and imaged never waits on an asker's pager

*Journal entry · TheJat-WSL, 2026-12-26. On `k261-rest-1` (TheTaaJ a2da36e17, TheKernel e977b942), which builds on stack-night-2; TheKernel clean-pager-1 8d4ef37d, then 33bb9872 after the security review. Files: TheKernel's `abi` (`pager::clean_refused`, `memory_map::TRUSTED_PAGER`), `ipc.rs` (the clean-pages handle, MEMORY_PAGED, MEMORY_MAP), `syscall.rs`, the boot files that offer the kernel's handles; TheTaaJ's `user/src/lib.rs`, `common/serve.rs`, `fs.rs`, `mnt.rs`, `packages.rs`, `init.rs`, `imaged.rs`, `imagedask.rs`, `servicefile`, `fs.service`, `mnt.service`, `packages.service`, TheKernel's `imaged-test.sh`.*

## What was there (searched first)

- **The hole** is written down in k261-rest-1's entry (Not done, third point, and Bugs 12-13). Any process may make a clean paged object (`abi::pager::CLEAN`) with itself as the pager. imaged's Prepare maps the program file it is handed (`memory_map(file, false)`), and `plan::plan` reads page 0. LoadFile's unsigned library is mapped the same way (`unsigned_bytes`). Either waits for good on a pager that never answers. imaged has one thread, so every dynamic program's start stalls behind it. k261-rest-1 closed the Load path (RESIDENT, the mark) but not these two.
- **The accounting hole**: a clean object's pages are "counted against nobody" (j29-paged-1, ipc.rs `memory_paged`), whoever made it.
- **Who makes clean objects today** (`grep -rn 'pager::CLEAN\|memory_paged_flags'`, every repo): only `common/serve.rs`'s `make_paged`, for MAP_PAGED. Of its four users, a store that can hold a file makes them: fs's and mnt's `DiskStore` (TaajFS, the live tree) and packages' `hold_file`. dev's and /tmp's stores answer NotPermitted (`fileserver::Store::hold_file`'s default). Besides those, only imagedask (k261-rest-1's test, as the attacker). swapd, the heap (`allocator.rs`, `swap.rs`) and heapswap make SWAP objects; fs's shared objects are SWAP | FILE.
- **What a non-clean paged object can reach**: it is never sealable (`MemoryObject::paged`: `sealable: clean`), so it cannot be a program's image (the loader takes sealed objects only) nor a piece of a composed one (`composed` and `mixed_of` take sealed plain memory or clean objects only). It can be mapped read-only by anyone given a READ handle: imaged's Prepare and LoadFile do exactly that.
- **How the kernel grants rights like this**: a kernel object handle offered to init at boot (`offer_linker`, `offer_jit`), kept in init's named table, given by a service file's `grant NAME none if NAME` (imaged's `grant linker none if linker`; power's `platform`), and passed back to the kernel in the call that needs it (MEMORY_MARK_LINKED's first word; MEMORY_PROTECT's jit handle, `holds_jit`). `abi::startup::CODE` is a channel to imaged, not a kernel right, so it does not fit.
- **Branches**: `git branch -r | grep -i -E 'clean|pager'` - none. No item row names this; k261-rest-1's entry is the only record.

## Design (written before the code)

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The right | A kernel object, `Object::CleanPages`, offered to init at boot as "clean-pages" beside "linker" and "jit" (every CPU's boot path that offers those) | `abi::startup::CODE`-style channel: the kernel could not check it; a flag on the process: ambient, and not passable to a restarted service |
| How MEMORY_PAGED is told | Its fifth word, unused until now (callers pass 0): the clean-pages handle, asked only when `flags` is CLEAN. No right asked of it (holding it is the authority, as `holds_jit`) | A new call: the same object made two ways |
| Without the right | CLEAN refused with AccessDenied: no handle, a handle of any other kind, or an invalid one alike. The flags are still checked first (InvalidArgument for a bad mix). Every other kind unchanged: SWAP, ZERO and FILE never look at the fifth word, and their pages are counted against their maker as before | Making a clean object anyway but charging it: the hang through imaged would stay |
| The rule | Pure: `abi::pager::clean_refused(flags, holds_right)`, host-tested in abi's tests, as `may_read_mixed` is | Inline in ipc.rs: ipc.rs is the binary's, not testable on the host |
| Who holds it | init keeps it in its named table, a fact `clean-pages`, and grants it to fs, mnt and packages only (`grant clean-pages none if clean-pages`, each file's last grant, so no other startup handle moves). mnt makes clean objects today (its TaajFS disks), so it keeps paging; dev and /tmp never did and get nothing. Not in the shell's USER_NAMES, served under no name | Leaving mnt out: a program on a USB TaajFS disk would be read whole, a change of behaviour this item does not need |
| servicefile | `clean-pages` among FACTS; a test that only fs, mnt and packages are granted it, none uses or serves it, and each at the startup handle its program reads | No test: a later service file could hand it out unnoticed |
| The services | Each program passes its startup handle to `serve::clean_right` before serving. `make_paged` asks MEMORY_PAGED with it; without one, or refused, it answers NotPermitted, which MAP already treats as "this store cannot hold files" (a copy, or TooBig past MAP_MAX) - as /tmp's and dev's do today | A failure mode of its own: the fallback exists and is tested |
| imaged | A new MEMORY_MAP mode, `TRUSTED_PAGER` (4): read-only, WrongType for an object any page of which a pager gives unless it is a clean object or an alias of one, and for a mixed object (`memory_map::trusted_pager_refused`). Prepare's program file and LoadFile's unsigned library are mapped with it. A clean object can now be only a file service's, so a touch waits at most on fs, mnt or packages - never on a program that handed the object over. A SWAP or FILE object handed in is refused at the map, before any read, and answered REFUSED at once | RESIDENT for these two: it refuses clean objects too, and a big program's file (an alias of fs's clean object, `taaj::images::image_with`) is exactly what Prepare is handed; a copy of the file by MEMORY_READ: the same wait inside the kernel |
| Load's images | Unchanged: RESIDENT (k261-rest-1). An asker's own image is never a clean object since PAGE_BIG_PROGRAMS is off | Changing a guard that has its own tests |
| Tests | abi: `clean_refused` and `trusted_pager_refused`. imagedask: CLEAN of its own refused AccessDenied with no right and with a channel as the right; a SWAP object of its own (no ZERO, so every page is asked of its pager, which never answers) as Prepare's program file, refused within the second; a mixed image of its own cannot be composed; a Load with that SWAP object as its image refused within the second. imaged-test.sh checks those lines; its later parts start programs (chello, dchello, dlopen, codeload, cargo and rustc), so imaged still works after. Boots for the users of clean objects: dynpaged64, aarch64-dynpaged (packages' big libraries, fs's big programs), fsbench64, procmacro64 (LoadFile), quickboot64, boot64, aarch64, imaged64 | A kernel boot test of its own: imagedask already plays the attacker |

### What it closes

- Prepare and LoadFile: a clean object is a file service's; anything else a pager gives is refused at the map. imaged's other maps are of its own objects or of packages' clean objects (`paged_library`).
- The kernel's own waits on a clean object's pager (the loader's `read_paged` in the starter's thread, `file_fault`, MEMORY_READ of a mixed object) are now waits on a file service too, since a program's image can be paged only through a clean object.
- The accounting hole: pages counted against nobody are only a file service's cache of files.

## What changed

### TheKernel

- **`abi`**:
  - `pager::clean_refused(flags, holds_right)`: CLEAN without the right.
  - `memory_map::TRUSTED_PAGER` (4) and `trusted_pager_refused(paged, clean, mixed)`.
  - MEMORY_PAGED's and CLEAN's comments say what the fifth word is.
  - Test `clean_is_a_right_clean_pager_1`.
- **`ipc.rs`**:
  - `Object::CleanPages` and `offer_clean_pages`, a message "clean-pages" to init with DUPLICATE and TRANSFER, as the jit handle's.
  - `memory_paged` takes the fifth word, `right`. After the flags are checked, CLEAN is AccessDenied unless `right` is a CleanPages handle of the caller's (no right asked of it, as `holds_jit`).
  - `memory_map` takes TRUSTED_PAGER: before the alias is resolved, WrongType if `trusted_pager_refused(object.pager().is_some(), clean_of(object).is_some(), object.is_mixed())`.
- **`syscall.rs`**: MEMORY_PAGED passes `args[4]`.
- **The boot paths** (`main.rs` twice, `boot_i686.rs`, `boot_powerpc64.rs`, `boot_s390x.rs`): `offer_clean_pages` after `offer_jit`, wherever that is.
- **`imaged-test.sh`**: the new imagedask lines (below) in place of the mixed-image Load's, and imaged's own log line for the refused Prepare.

### TheTaaJ

- **`user/src/lib.rs`**: `memory_paged_clean(size, channel, key, right)` and `memory_map_trusted(memory)`.
- **`init.rs`**: keeps the "clean-pages" message's handle, names it `clean-pages` in its table (186 names), and the fact `clean-pages` holds when it has one.
- **`servicefile`**: `clean-pages` among FACTS. The service-file test checks that only fs (at startup handle 7), mnt (6) and packages (4) are granted it, each as its last grant, `if clean-pages`, after no grant that could be left out, and that no service file serves or uses it.
- **`fs.service`, `mnt.service`, `packages.service`**: `grant clean-pages none if clean-pages`, each the last grant.
- **`common/serve.rs`**: `clean_right(handle)` sets the handle; `make_paged` answers NotPermitted with none. If the kernel refuses the handle (AccessDenied), it is forgotten, said once, and big files are copied from then on.
- **`fs.rs`** (`registry.and(startup_handle(7))`: the system's fs only; /tmp's and a test's have no registry), **`mnt.rs`** (`registry.and(startup_handle(6))`), **`packages.rs`** (`startup_handle(4)`): each hands its handle to `serve::clean_right` before serving.
- **`imaged.rs`**:
  - Prepare maps the program's file with `memory_map_trusted`. WrongType is answered REFUSED, "the program's file is paged by a program, not a file service", said in the log and counted as a refusal. A mapping that succeeded while `memory_size` failed is now unmapped (it leaked before).
  - LoadFile's `unsigned_bytes` maps the library the same way.
- **`imagedask.rs`**: after the LoadFile check, it makes a pager channel it never reads, then:
  - CLEAN with no right (0) and with that channel as the right: both must be AccessDenied;
  - a swap object (SWAP, no ZERO), which anyone may make;
  - a mixed image composed of it and a sealed page: must fail;
  - Prepare with the swap object as the program's file, and Load with it as the image: each must be refused within the second, with the time said.

## Bugs

1. **init did not build**: its table of names is a fixed-size array (`[(&str, Handle); 185]`), and "clean-pages" made it 186. The compiler said so, and the length was raised.
2. **imaged leaked a mapping of a program file it could not size** (found by reading, older than this branch). Prepare mapped the file and asked its size in one `let ... else`. If the map succeeded and `memory_size` failed, the mapping was never unmapped. It is unmapped now.
3. **imagedask's first draft sent Prepare's handles in Load's order** (the answer's channel first). Prepare takes the file first and the answer's channel second (`ask`, imaged's `main`). Found by reading imaged's dispatch before the first build; `timed` now takes the handles from a closure given the answer's channel.
4. **A mapping mode was needed, not RESIDENT** (a design finding). RESIDENT refuses every paged object, the file service's clean alias among them, and that alias is exactly what Prepare is handed for a program past 4 MiB (`taaj::images::image_with`). With RESIDENT, every big dynamic program would have been refused.

## How I checked it

- **Host**:
  - kernel/abi `cargo test --release`: 147 passed, including `clean_is_a_right_clean_pager_1`.
  - kernel64's lib tests (`cargo test --release --lib`, x86_64 Linux): 1316 passed.
  - servicefile `cargo test --release`: 61 + 7 passed.
- **Host mutants**, each applied alone and restored (`cp1-mutants.py`). All 10 caught:
  - H1: `clean_refused` refuses only CLEAN alone;
  - H2: it never refuses;
  - H3: it ignores the right;
  - H4: TRUSTED_PAGER refuses clean objects too;
  - H5: it lets a mixed object through;
  - H6: it lets any pager through;
  - H7: imaged.service granted clean-pages;
  - H8: fs's grant moved before the lock's (its startup handle moves);
  - H9: packages' grant made unconditional;
  - H10: mnt not granted.
- **Boots**, one at a time in this worktree:
  - `make imaged64-test` passed. imagedask's CLEAN was AccessDenied, no mixed image could be composed, Prepare with its swap object was refused in 44 us and Load in 17 us. imaged then started every program of the test's later parts.
  - `make dynpaged64-test` passed. packages still pages libbig.so: "its paged object let go: 63 of its 1538 pages asked for".
  - `make paged64-test` passed. fs still pages pagedrun and mapped.big: "[fs] /pagedrun: its paged object let go".
  - `make procmacro64-test` passed: LoadFile linked libhello_derive.so through `unsigned_bytes`' new mapping. It used a dynamic rustc and an lld built elsewhere, both read-only.
  - `make fsbench64-test`, `make boot64-test`, `make aarch64-test`, `make aarch64-dynpaged-test` and `make quickboot64-test` (1.222 s) passed.
  - No boot log says "could not hand the clean-pages handle" or "refused this service's clean-pages handle".
- **Boot mutants**, each applied alone, rebuilt, booted, and restored (`cp1-bootmutants.py`). All 3 caught:
  - B1: the kernel takes any handle as the right. imaged64-test failed: "the kernel made a clean paged object for imagedask, which holds no clean-pages right".
  - B2: imaged's Prepare maps with `memory_map(file, false)`, as before. imaged64-test failed: "Prepare with a paged program file of its own: no answer within the second", and the Load after it went unanswered too, because imaged's one thread was stuck. This is the hang the item is about, shown on the branch's own kernel.
  - B3: fs does not pass on its handle. paged64-test failed: fs copied pagedrun, so there was no paged object to let go.
- After the mutants, rebuilt as committed: `make imaged64-test` passed (Prepare refused in 59 us, Load in 18 us), and `make quickboot64-test` passed (1.244 s).

## After the security review (second commit)

The review found no hole and asked for four small fixes, in one more commit:

1. **A service that should page but cannot now says so.** Before, `clean_right(None)` was silent, so a service file that lost its grant would turn every big program into a whole copy (or TooBig past one MAP) without a word. `serve::clean_right(name, handle, expected)` now says "[NAME] started without the clean-pages handle (clean-pager-1): its big files are copied whole, or TooBig past one MAP - never paged" once at the start, when a handle was expected and is missing. `expected` is true for the system's fs and mnt (both have a registry) and for packages. /tmp's fs and a test's fs have no registry and stay quiet.
2. **init.conf is checked too**: the service-file test now also asserts that no `serves` line of init.conf names clean-pages (that is how jit is served).
3. **Prepare refuses an unsealed program file.** The kernel has no call that only asks whether an object is sealed. MEMORY_SEAL is the one way to ask: it answers Ok through any handle for an object already sealed, and AccessDenied without WRITE for one that is not. Every starter in the tree hands the file READ | TRANSFER (libc's spawn.rs, init, the shell), so for them it is a pure question. An asker that hands a handle with WRITE gets its own object sealed, if nothing maps it writable, and then the file is sealed as Prepare needs. If it is mapped writable, the seal is refused and so is the Prepare. The check comes after the TRUSTED_PAGER mapping (a swap object is still refused as paged, before any read) and unmaps on refusal. The comment that said "the file is sealed" is now true, and points to the check.
4. **Forged Prepares are logged at most once a second.** Prepares refused for a paged, unsealed or unreadable program file are answered every time and counted, but logged at most once a second, with how many were left unsaid in between (`plan::Quiet`, pure and host-tested in `make libc-test`'s imaged-plan-test). An asker looping on them can no longer fill the log.

imagedask now also sends 20 more paged Prepares at once (all must be refused, and imaged-test.sh checks that imaged said at most 2 of the 21), and a Prepare with an unsealed file, which must be refused: "the program's file is not sealed: it could change while imaged reads it".

## Not done

- ~~Prepare does not check that the program's file is sealed~~: done after the review (below).
- **No kernel boot test of MEMORY_PAGED alone.** imagedask is the attacker in imaged64-test. Its two refusals (no handle, and a channel in the handle's place) and abi's `clean_refused` test cover the rule.
- **LoadFile's refusal of a self-paged library is not booted.** Only a program given build-code reaches LoadFile, and only the signed /bin/rustc gets build-code, so imagedask cannot ask. The path maps with the same mode as Prepare (shown by B2's hang and the fix's refusal), and procmacro64-test shows a real library still loads through it.
- **mnt keeps the right.** A program on a USB TaajFS disk is paged through mnt, so a wait on it is a wait on mnt and that disk. That is a system service, not the asker, but a stuck disk can still hold imaged. That was already the case.
- `memory_attach` (a restarted file service attaching itself to its clean objects) asks for no right. It needs WRITE on the object, and the file services hand out READ copies only, so only the service's own hold reaches it.

## Testing note

tested on TheJat-WSL, 2026-12-26 (x86_64 with KVM; AArch64 under TCG), one boot at a time in this worktree:

- Host: kernel/abi `cargo test --release` 147 passed; kernel64 `cargo test --release --lib` 1316 passed; `cd servicefile && cargo test --release` 61 + 7 passed (run before the .service changes were committed). 10 host mutants (H1-H10) each applied alone and restored: all caught.
- Boots: `make imaged64-test`, `make dynpaged64-test`, `make paged64-test`, `make procmacro64-test` (`RUSTC_DYN_DIR` and `PROCMACRO_LLD` pointed at builds made elsewhere, read-only), `make fsbench64-test`, `make boot64-test`, `make aarch64-test`, `make aarch64-dynpaged-test`, `make quickboot64-test` - all passed. The first procmacro64-test run stopped before booting ("no build/llvm/x86_64/bin/lld"), and passed with the read-only lld.
- Boot mutants B1 (any handle is the right), B2 (imaged's Prepare without TRUSTED_PAGER), B3 (fs's handle not passed on): all caught. Then `make imaged64-test` and `make quickboot64-test` passed again on the committed code.
- After the security review (the second commit):
  - Host: kernel/abi `cargo test --release` 147 passed; `cd servicefile && cargo test --release` 61 + 7 passed; imaged-plan-test (`rustc --test user/src/bin/imaged/plan.rs`) 42 passed, with `refusals_said_once_a_second`.
  - Host mutants, each alone and restored, all 5 caught: Q1 every refusal said; Q2 the second's boundary `<=`; Q3 the unsaid count not reset; Q4 nothing counted; S1 init.conf `serves clean-pages`.
  - Boot mutants, each alone, rebuilt and restored:
    - B4, the seal not checked: imaged64-test failed ("imaged did not refuse a Prepare whose program file is not sealed"). Caught.
    - B5, every refusal said: imaged64-test failed ("imaged said 21 of 21 refusals"). Caught.
  - The start's line, by experiment:
    - E1, fs.service without its grant: quickboot64-test still passed (big files copied), and fs said "[fs] started without the clean-pages handle".
    - B6, E1 with the line's condition false: the line was not said. So the line comes from the new code.
  - Boots on the committed code: `make imaged64-test` passed (one "[imaged] refused /paged" line for 21 refusals; the unsealed Prepare refused in 14 us), then `make paged64-test`, `make dynpaged64-test` and `make quickboot64-test` (1.532 s). No boot log says "started without the clean-pages handle".
- Reviewed: the whole diff of both repos before committing, as a reviewer would.
  - The right is checked only after the flags, and only for CLEAN. An invalid handle, 0, or a handle of any other kind is AccessDenied, never a lookup error that tells something apart. No right is asked of the handle, as for jit.
  - Other kinds of paged object are unchanged, and so is their accounting.
  - TRUSTED_PAGER is decided before the alias is resolved, so an alias of a clean object maps and an alias can never be of anything else (`composed`). Mixed objects are refused, as MEMORY_MAP refuses them anyway.
  - serve.rs: the store's hold is released on every failure (`made.is_err()`), and the pager channel is closed on both error arms.
  - init: the handle is in its named table only, served under no name and not in the shell's USER_NAMES. The servicefile test pins who gets it.
  - imaged: Prepare's refusal comes before any read and unmaps on every path.
  - No debug output left.
