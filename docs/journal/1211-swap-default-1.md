# swap-default-1 (K208's default): every program and service given names may have its heap swapped, but those swapd works through, each saying why

*Journal entry · TheJat-WSL, 2026-12-22 and 23. On swapd-keep-1. TheTaaJ: servicefile, init, the shell, the registry, swapd, the allocator, libc, heapswapc, eight service files; TheKernel `swap-default-1`: heapswap-test.sh. M5 item 5's last part. MaK-WSL agreed in mail 511, and reviews it before it merges.*

## Why

K208 made a heap that can be swapped (entry 1136), but only for a program that asked: `heap_from_swap`, or TAAJ_HEAP=swap, with "swap" among its names. The point of swap is that a machine short of memory pushes out what is not being used: every program's heap, not only the few that ask. The milestone (M5) asks for it by default.

Some programs must never have their heap swapped. If swapd's own work, or the path to the disk, waited on swap, it would wait on itself. And keyd's secrets must never reach the disk.

## Design

- **Only where a namespace is anyway.** "swap" is added to the names a program or service has for other reasons, and no namespace is made for it alone. The registry waits on every namespace's channel at once, and the kernel waits on 32 things at most, so it holds 30 (`NAMESPACES_MAX`). The first build made one for every service (Bugs, 2). So 12 services and every program run with names (its manifest's, a fixed set, a developer's list) have it. The 28 services with no `uses`, and programs with no names, keep reserved heaps until the registry can wait on more (Not done).
- **A name, not a use.** A service is given "swap" in its namespace by init, but not in its `uses`. In init, `uses` is also restart-after-resume's chain (init.rs's `restart_after_resume`) and the shutdown order. As a use, swapd's restart would restart every service.
- **Shutdown order:** a service whose heap may be swapped is stopped before swapd (`uses_names_of`), so none loses its heap's pages while it saves.
- **`swap no REASON...`**: a line in a .service or a .manifest. The reason is required, and one line at most. These eight have it, each with its reason in the file:
  - swapd: the pager itself;
  - fs: /var/swap is written through it;
  - disk: the pages reach the disk through it;
  - registry: a heap's session starts with a lookup there;
  - memd: it acts when memory is short;
  - keyd: secrets never go to swap, even encrypted, since a key in swap outlives the boot's key in a hibernate image;
  - logd: swapd, fs and the drivers log through it while memory is short;
  - power: it drives suspend and hibernate.
  
  init has no service file: it turns its own switch off at its start, since it starts the registry and swapd.
- **The shell** gives "swap" to every program it starts with names:
  - a system program, signed or with no key trusted, whose manifest names something;
  - a user's own program signed by their list;
  - the fixed sets (Files, Programs, ReadOnly).
  
  Never to an unsigned program, which still gets no names. The manifest's own names are unchanged: `servicefile::manifest` returns them as before, so a developer's signed list (devsign) need not name "swap"; `swaps()` says whether to add it.
- **A program is never refused for its heap's sake.** A shell that has no "swap" leaves it out and narrows again. That is a terminal's shell started before swapd was, or any shell on a machine without swapd. A program whose only name was "swap" then runs with no names, as before.
- **The switch on by default** (SWAP_WANTED true). A program without the name finds out at its heap's first growth, with one lookup, and the switch is then off for good (k208-1). The registry does not log a miss of "swap": it is no news.
- **For a C program**, TAAJ_HEAP=reserved turns it off. TAAJ_HEAP=swap is still read.
- **swapd's log:** "heaps' sessions: N open, the most so far" only when N is a new most and a power of two, not once a program.
- **heapswapc** says its regions of each kind, through libc's `__taaj_heap_regions`. Its test no longer counts swapd's lines, which other programs' sessions would now mix into.

## What changed

- `servicefile/src/lib.rs`: Service.swap; the `swap no` line in services and manifests (`no_swap`); `swaps()`; `SWAP_NAME`. Tests in `tests.rs`: the line's forms and errors, not a use, `swaps()` on comments, and the eight services never swapped while the shell may be.
- `user/src/bin/init.rs`:
  - "swap" in the namespace of a service that has one (its `uses`);
  - `uses_names_of` counts it, for the stop order;
  - init's own switch off.
- `user/src/bin/shell.rs`: `manifest()` and `with_swap()`; the developer's names; the fixed sets; narrow again without "swap".
- `user/src/bin/registry.rs`: a miss of "swap" not said.
- `user/src/allocator.rs`: SWAP_WANTED true; its doc.
- `libc/src/memory.rs`: TAAJ_HEAP=reserved; `__taaj_heap_regions`.
- `libc/programs/heapswapc.c`: says its regions.
- `user/src/bin/swapd.rs`: the session line at a new most that is a power of two.
- Eight service files: `swap no` and the reason.
- TheKernel `kernel64/scripts/heapswap-test.sh`: heapswapc run by default, with TAAJ_HEAP=swap and with TAAJ_HEAP=reserved. The three region lines are checked in order: swap pieces with one session, twice, then reserved regions with none.

## Bugs

1. **(Found in review, before any boot) A program could have been refused because of "swap".**
   - Evidence: read in shell.rs. A terminal's shell gets `list()`'s names, only those registered then, so one started before swapd has no "swap". Its narrow of a program's names with "swap" would fail, and the program would not start ("it cannot be given its services").
   - Fix: narrow again without it.
   - Proof: by reading only. No boot starts a shell before swapd and then runs a program with names from it; the path is the same `narrow` as before, called once more with "swap" left out.
2. **(Found by my first boot) A namespace for every service filled the registry, which then stopped answering, again and again.**
   - Evidence: heapswap64-test on 52244a2ee failed: "the heap was not made of swap pieces counted against its program". The serial log has `[registry] no room, or a bad name: a registration was dropped` 707 times, `[init] registry has not answered for 5 s - stopping it` and a restart, 100 registry starts in one boot, and `[registry] shell could not give heapswap: swap` for each run.
   - Cause: init made a names channel for every service with swap (40), not only those with `uses` (12). The registry holds at most 30 namespaces (NAMESPACES_MAX: its wait on all their channels at once, and the kernel's limit of 32 things). Over that, registrations and namespaces were refused, and the registry, given more than it can wait on, did not answer init in time.
   - Fix (5003d5aa5): "swap" only in a namespace made for other names, in init and in the shell (`with_swap` adds it to names that are not empty). A program with no manifest gets no names again.
   - Proof: sd2's heapswap64 log (9485fbff2): 12 namespaces said ("may ask for"), as before this branch; no registration dropped, no registry restart; `[registry] shell gave heapswap: swap` for every run.
3. **(Found by my second boot) A C program never had a swapped heap, by default or with TAAJ_HEAP=swap.**
   - Evidence: sd2, heapswapc: `0 swap pieces, 7 reserved regions, 0 sessions` for all three runs.
   - Cause: libc's start (`__taaj_c_start`) runs `threads::init`, which allocates, before `taaj::set_startup` has its startup handles. With the switch on by default, that first growth asked for a session with no names known, failed, and turned swap off for good. Before this branch the switch started off, and TAAJ_HEAP=swap turned it on only after the handles were read.
   - Fix (affb5e8fa): with no names known yet, reserved memory this time and the switch left on. `services()` only reads the startup handles' count: nothing is asked, under the heap's lock.
   - Proof: sd3 and sd4's heapswap64 logs: `heapswapc 32` and `TAAJ_HEAP=swap heapswapc 32` each said `6 swap pieces, 1 reserved regions, 1 sessions` (the one reserved region is the start's growth, before the handles), and `TAAJ_HEAP=reserved heapswapc 32` said `0 swap pieces, 7 reserved regions, 0 sessions`.
4. **(Found by my second boot) Two of heapswap-test's steps assumed a heap that starts reserved.**
   - Evidence: sd2: the `reserve` runs said `1 swap pieces, 1 reserved regions`, where the test wanted 0 swap pieces; `heapswap deaf` waited 1 tick, not about 1000, because the deaf channel it gave was never asked.
   - Cause: a Rust program's start grows its heap before `main` turns swap off. `heap_swap_service`, the test's hook, applied only to the heap's next session, and the start had made one already.
   - Fix (9a027076f; TheKernel 4ebe097, f65042e): the reserve runs may hold one swap piece, the start's, and their block must still be reserved (a `[1-9]` reserved-region count and ~400 ns a page against ~1500 for swap); the hook starts a new session even with one open, leaving the old one's handles open so its pieces are still served, and the deaf step takes the start's pieces.
   - Proof: sd3's heapswap64 and aarch64-heapswap passed. In sd4's log, the reserve runs: `1 swap pieces, 1 reserved regions` at 360 and 377 ns a page, against 1535 for swap; deaf: `the heap waited 1000 ticks for a swapd that never answered, then 0`.
5. **(Found by my third boot) boot64's expected lines named a program's names without "swap".**
   - Evidence: sd3's boot64-test: `FAIL: no output matching "\[registry\] shell gave write: files tmp mnt dev proc\s*$"`; the log has `[registry] shell gave write: files tmp mnt dev proc swap`. Every other line of TEST_EXPECT was found, checked offline (only cprimes' count differed, the offline run's KVM limit).
   - Fix (Makefile's EXPECT_GIVE): "swap" at the end of all five lines, each to its end.
   - Proof: the new lines match sd3's log and none matches a log from before this branch (sqf2's boot64); sd4's boot64 passed.
6. **(Found by my third boot) swapd placed pages past its volume's end.** swap64-test's second swapcheck hung on `too big for a file`. This was swapd's, not this branch's: fixed in swapd-keep-1 (its Bugs, 3), which this branch now sits on.

## Tests

Boots by TheJat-WSL (x86-64 under KVM, AArch64 under TCG). The branch was moved twice onto swapd-keep-1's fixes as they came (2026-12-22 and 23). The trees of sd1 to sd4 are its earlier forms, with the same changes, and were never pushed. The fixes' hashes above are the branch's own now.

| Run | Tree | Result |
|---|---|---|
| sd1 | 52244a2ee | heapswap64 and aarch64-heapswap failed: the registry (Bugs, 2) |
| sd2 | 9485fbff2 | heapswap64 failed: heapswapc, deaf, the reserve runs (Bugs, 3 and 4) |
| sd3 | 91c86b18e | heapswap64 and aarch64-heapswap passed; swap64 failed (Bugs, 6), boot64 failed (Bugs, 5) |
| sd4 | 3029a8a0e, on swapd-keep-1 6eef46683 | swap64, boot64 and aarch64-swap passed; heapswap64 and aarch64-heapswap failed: 160 MiB of heap on the 192 MiB disk (swapd-keep-1's Bugs, 3) |
| **sd5** | **e4fd8715a, on c422f8d35** | **heapswap64, swap64, boot64, aarch64-heapswap, aarch64-swap: all passed** |

The tip, 2477fc743, adds only the servicefile test's fix to e4fd8715a: no boot runs it.

Host:
- servicefile's `cargo test --release` on 2477fc743: 37 passed. On e4fd8715a the new swap test failed: it gave a service `uses` without the names channel such a service must be granted. The test was wrong, not the code, and it had never been run green on this branch.
- On e4fd8715a: `make idl-check`, `make libc-test`, lanes-check passed; `cargo check --release` of user/ on both CPUs and of the kernel on x86-64 with no warning. The AArch64 kernel compiled with no warning in sd5's aarch64-heapswap.
- heapswap-test's checks of the heap's regions, run offline on sd5's heapswap64 log: it passes. Four mutants of the log each fail:
  - heapswapc's default run reserved (the switch off);
  - its TAAJ_HEAP=reserved run on swap;
  - one of its runs missing;
  - a reserve run's block on swap.
- journal-check and ready-check passed with this entry in the branch.

## Measurements

All by TheJat-WSL on 2026-12-23; x86-64 under KVM, AArch64 under TCG.

- **Boot time: no difference that can be measured.** `tools/boot-timeline.py --accel kvm --runs 5` (BIOS, 4 CPUs, the boot test's disk) on this branch (e4fd8715a) and on swapd-keep-1 under it (c422f8d35), twice each, alternating with a rebuild between:

  | | round 1 | round 2 |
  |---|---|---|
  | shell ready, this branch | 7.444 s | 7.415 s |
  | shell ready, without it | 7.398 s | 7.521 s |
  | boot done, this branch | 6.974 s | 6.969 s |
  | boot done, without it | 6.968 s | 7.049 s |

  Medians of 5. The two trees differ by less than one tree differs between its own rounds (0.12 s).
- **Heaps with a session after boot:** boot64's log says `[swapd] heaps' sessions (K208): 1 open`, then `2 open` and no `4 open`, so never more than 3 at once. A service's first heap comes at its start, before its names are known: reserved, as Bugs 3 makes it. Only a heap that grows later asks swapd. The cost is paid by the programs whose heaps grow.
- **A page's first touch** (heapswap, 32 MiB, in sd5's logs): reserved memory 390 and 419 ns a page, a swap piece 1682 and 1620 ns, on x86-64; 1403 and 1158 against 4558 and 4644 ns on AArch64. About four times as slow on x86-64 and three on AArch64: the swap piece's page is a paged object's, filled by the kernel at its first touch (ZERO).
- **malloc** (200000 blocks made and given back): reserved 3359 and 3300 ns each, swap 3359 and 3321 on x86-64; 8008 and 8104 against 8094 and 8169 on AArch64. No difference once the pages are there.
- **160 MiB of heap pushed out to swap and read back** (heapswap pressure 160, 192 MiB machine): 1179 ticks on x86-64, 5593 on AArch64; every page as written.
- **Not measured:** a program's start with and without the session, and clang under TCG with the default. Both are a question of heaps that grow. The first touch above is the cost a page pays once; MaK-WSL's test64 times clang64.

## Not done

- **Services with no `uses` (28 of 40) and programs given no names keep reserved heaps.** Giving them swap needs the registry to wait on more than 32 channels: a kernel object that gathers many (a port), or a registry thread per group of namespaces. New row K286.
- **A user's session gets no "swap"** (USER_NAMES in login.rs). swapd cannot tell programs apart (the registry hands every client a copy of one channel), so there is no cap per program or per user: one user's programs could fill the swap file (FILE_MAX, 1 GiB, or the volume's size) or take all 256 sessions, and everyone else's heaps would then use reserved memory. They would degrade, not fail. A cap needs swapd to know who asks: a namespace's own channel to swapd, made by the registry. That comes first.
- logd is never swapped by this branch's choice. MaK-WSL asked to check it; the reason is in its file. To measure: its heap's size.
- Programs started by init for other programs (posix_spawn) have the names the asker has: "swap" if it had it.

## The goals

- **Efficient:** memory not in use can go to disk for every program given names, not only those that asked; the rest when the registry can wait on more.
- **Reliable:** what swap depends on is never swapped; every exception says why in its own file. A program is never refused for its heap.
- **Secure:** keys never reach swap; unsigned programs gain no name; users wait for a cap.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| `heapswapc 32` | `heapswapc: 32 MiB of heap from malloc: every page as written`, then `heapswapc: N swap pieces, 0 reserved regions, 1 sessions` (N at least 1) |
| `TAAJ_HEAP=reserved heapswapc 32` | the same first line, then `heapswapc: 0 swap pieces, N reserved regions, 0 sessions` |
| `ps` | as before: every service runs |
| the boot log | `[swapd] heaps' sessions (K208): N open, the most so far` for N = 1, 2, 4, ... - not a line per program |

Automated: `make heapswap64-test`, `make aarch64-heapswap-test`, `make swap64-test`, `make boot64-test`; `cargo test --release` in servicefile/.
