# Merge plan: the spawn and shared-library branches, and the sched lane's leftovers (Track A)

*MaK-WSL/sched (Track A), 2026-12-11. In the shape of `sched.md`. It covers:*

- *K212's spawn branches and K216's shared libraries;*
- *the two K157 halves on Track C's stack, `spawn-6` and `perf-loop-1`;*
- *the lane's small leftovers.*

Tried against `main` at c0a3b1f37 (TheKernel f077e10), with the branches as they were on origin on 2026-12-11. If any of them moves, run the trial again (see "How it was tried").

## What other lanes' branches come first

| Branch(es) | Needs first, or meets | Whose | What |
|---|---|---|---|
| `spawn-2`, `spawn-3`, and everything on them (`imaged-1`, `shlib-2` to `-11`, `spawn-4`, `spawn-5`) | `sh-1` (which carries `lanes-1`) | TheJat-WSL | `spawn-2` is built on it. Merges clean |
| `shlib-2` and up | `hardfloat-1`, either before or after | Track F | Meets `spawn-5` in `memory_object.rs` (C below). Its own `play.rs` has an unused import warning (`Format`), which is not this stack's |
| `shlib-8` and up | `j57-3` to `-5` (exec) | Track B | Section O of `terminal-shell.md`: resolved and checked here (D) |
| `shlib-11`'s `init.rs` | `debug-init-stopped` | Track D | init's reply-then-log (spawn-3) against "stopped at its entry" (E) |
| `shlib-11`, against Track C's power stack (`idle-states-1`, and so `idle-loop-1`, `spawn-6`, `perf-loop-1`, `sched-14`) | — | Track C | abi's call list (F, **not** a plain keep-both), the shell's names in the Makefile, `shell.service`, `init.rs` (G) |
| `spawn-6` | `idle-loop-1` (sched.md's line 13: `idle-states-1` and `sched-13`) | Track C, ours | its zeroing runs in `idle_round`. After `sched-24` to `-26` it meets the same idle loop as sched.md's F (H) |
| `perf-loop-1` | `pss-2` (on `idle-states-1`) | Track C | the scheduler's half of K157's P-states |
| `sysinfo-1` | `boot-5` | boot lane (ours) | stacked on it: both change the Makefile and the boot chapter |
| `k228-step0-note` | `lanes-1` | TheJat-WSL | one row in K228's table |
| `shlib-11` against the sched branches | `sched-20`, `sched-22` | ours | abi's call list only: keep both (the plain keep-both is right here, unlike F) |

## The order

| # | Branch | On | Item | Conflicts, against the lines before it |
|---|---|---|---|---|
| 1 | `spawn-1` | main | K212 step 1, K265: a start taken apart and timed (measuring only) | none |
| 2 | `shlib-1` | main | K216, J90: the design and imaged's protocol | none |
| 3 | `spawn-2` | `sh-1` | K212 step 2: libc's and init's steps timed | none |
| 4 | `spawn-3` | `spawn-2` | K216's first code: libc asks imaged | none |
| 5 | `imaged-1` | `spawn-3`, `shlib-1` | the first imaged | none |
| 6 | `shlib-2` | `imaged-1` | linking ahead of time; each program's float ABI | none |
| 7 | `spawn-4` | `shlib-2` | .bss filled when first touched; the page plan | the kernel pointer only |
| 8 | `spawn-5` | `spawn-4` | libc.so's pages shared between programs | kernel: `memory_object.rs`, with `hardfloat-1` (C) |
| 9 | `shlib-3` | `spawn-5` | thread-locals in several objects | none once C is in |
| 10 | `shlib-4` | `shlib-3` | every library's constructors and destructors | none |
| 11 | `shlib-5` | `shlib-4` | RELRO | none |
| 12 | `shlib-6` | `shlib-5` | dl_iterate_phdr per object | none |
| 13 | `shlib-7` | `shlib-6` | dlsym, dladdr, dlopen of what the image holds | rows only |
| 14 | `shlib-8` | `shlib-7` | dlopen of a library loaded later (calls 82 to 84) | rows, `abi.lock` (keep both) |
| 15 | `shlib-10` | `shlib-8` | dlsym(RTLD_NEXT) | rows only |
| 16 | `shlib-9` | `shlib-10` | a late library's thread-locals | rows only |
| 17 | `shlib-11` | `shlib-9` | libc.so's own memcpy and the like | none |
| 18 | `k228-step0-note` | `lanes-1` | a note | none |
| 19 | `night-checks-2` | main | the night runner's two fixes | none |
| 20 | `smp-selftest` | main (old base) | the smp self-test names the missing CPU | none |
| 21 | `boot-5` | main | K259's first steps (the boot lane's; here because `sysinfo-1` is on it) | the kernel pointer only |
| 22 | `sysinfo-1` | `boot-5` | K227: sysinfo, lsdev, the About page (call 74) | kernel: `devices.rs`, `abi`; TheTaaJ: `Makefile` (I) |
| 23 | `spawn-6` | `idle-loop-1` | K212 step 4's rest: frames zeroed ahead by idle CPUs | after `shlib-11`: D's `process.rs` line, G; after sched.md's `sched-14`: `kernel64/Cargo.toml`; after `sched-26`: H |
| 24 | `perf-loop-1` | `pss-2` | K157's P-states, the scheduler's half | after `shlib-11`: G, and `docs/items/era-27.md`; after `spawn-6` or `sched-14`: chapter 5 (docs: keep both) |

**Merge every line's own tip, not only the top.** Each of `shlib-2` to `shlib-5`, `spawn-4` and `spawn-5` has one commit, "the kernel at X (imaged-test's comment: taaj:sha256)", that the branch above it does not have. `shlib-6` has its testing note. Each kernel is inside `shlib-11`'s kernel, so the only conflict is the kernel pointer: take the later one.

**Not merged: `slow-kill`.** `main` fixed the same failure in another way: ten tries (`TRIES`, journal entry 250), where `slow-kill` keeps three and prints each one's ticks. Its kernel conflicts at exactly that loop (`selftest/user.rs`). If wanted, its message ("every try's ticks") is a few lines on top of `TRIES`. Merging the branch would put three tries back. The user can close it.

**`devices-acpi-2`, `devices-install`:** the devices lane's, not in this plan.

## The conflicts, and how to resolve them

- **Rows and `idl/abi.lock` (most lines):** keep both, as `tools/merge-rows.py` does.
- **C. `memory_object.rs`, `spawn-5` with `hardfloat-1`:** `hardfloat-1` adds the field `on_free` (a display's screens given back), and `spawn-5` adds `parts` (a composed object's parts).
  - Keep both fields in all six conflict regions.
  - In `drop`, put `drop(self.on_free.take());` first, then `spawn-5`'s early return for a composed object.
  - **Two initialisers merge with no conflict but do not compile.** `MemoryObject::pieces` needs `parts: Vec::new()`, and `spawn-5`'s `MemoryObject::composed` needs `on_free: None`. The trial's `cargo check` found them.
- **D. `shlib-8`/`spawn-4` with `j57-5`** (`terminal-shell.md`'s O), each resolved and checked:
  - `abi`: calls 82 to 84 and 85, 86 all in `call`. A keep-both is right: J57's side is only calls, so `shlib-8`'s `mod image` stays after `call`'s `}`.
  - `syscall.rs`'s list: keep both.
  - `process.rs`, three places: `if !prepaid && !process.charge_own(1)` (with spawn-4's comment). Each give-back becomes `if !prepaid { process.uncharge_own(1); }`.
  - `process.rs`, `load`'s counters: keep J57's `let mut own = 0u64;` and drop `let mut pages_shared`, whose uses `spawn-4` removed.
  - **Needed, not a conflict** (J57-4's journal asks for it): the stub's teardown (`thread_reaped`) drops the record's images as well as its mappings:

    ```rust
    let images = core::mem::take(&mut *process.images.lock());
    drop(images);
    ```

    This goes after `drop(mappings)`. Without it, a stub would keep its program's and its libraries' objects until the process ends.
  - `libc/src/spawn.rs`: take `shlib-11`'s block (`prepared(...)`, the times) and pass `exec` on, as in `ask_init(&file, &directory, image, name, arguments, standard, environment, root.as_ref(), exec)`. An exec of a program linked against libraries starts from imaged's image, as a spawn does.
  - `init.rs`, the start: `shlib-11`'s `timed` and `before_kernel` first, then J57's `match (ticket.0, image) { (Some(ticket), image) => taaj::prepare_exec(...), (None, Some(image)) => spawn_image, (None, None) => spawn }`.
  - `init.rs`, the log: `shlib-11`'s order (the reply, then the line), with J57's words: `let what = if ticket.0.is_some() { "prepared an exec of" } else { "started" };` and `println!("[init] {what} {} for {asker}{}", ...)`.
  - The `named` array's length came out right (112), and `cargo check` confirmed it.
- **E. `init.rs`, `shlib-11` with `debug-init-stopped`:** the same lines as D's log.
  - Keep `shlib-11`'s order: the reply first, then the line, then the times.
  - The reply is `debug-init-stopped`'s: `if taaj::send(to, b"ok", &[process]).is_err() { close(&[process]); }`, so a stopped program whose asker is gone is let go.
  - The line takes its `", stopped at its entry"`.
  - With J57 too, the line takes `what` as well.
- **F. `abi/src/lib.rs`, `shlib-11` with Track C's stack: not a keep-both.**
  - Track C's side ends `call` (calls 72 to 80) and then starts the modules `idle`, `energy` and `thermal`. `shlib-8`'s side is calls 82 to 84, then `}`, then `mod image`.
  - A plain keep-both puts 82 to 84 inside `thermal`. It still compiles in `abi`, and its tests pass, but the kernel does not compile.
  - Put 82 to 84 at the end of `call`, before Track C's `}`. Then `mod image` goes after Track C's modules.
  - Checked: the kernel's `cargo check` was clean.
- **G. TheTaaJ, `shlib-11` with Track C's stack:**
  - `Makefile`'s `EXPECT_NAMES`: the shell's names are both sides' (`system.debug` and `power.watch` from Track C, `imaged` from `shlib-8`).
  - `user/services/shell.service`: `uses ... packages power.watch imaged`.
  - `init.rs`: Track C's system handle in three (`system`, `system.debug`, `system.power`) beside `shlib-8`'s lines: keep both.
- **H. `spawn-6` after `sched-24` to `-26`:**
  - The idle loop is sched.md's F again: the `HOTPLUG.off_wanted` check, then `idle_round`.
  - `IdleHere` keeps `spawn-6`'s `work_ahead`.
  - `sched.rs`'s `Cpu` fields and `IdleCpu` beside `Offline` are sched.md's E.
  - With `spawn-6` after `shlib-11` and `j57-5`, `process.rs`'s fault path is `mm::zeroed_program_frame()` with D's `if !prepaid { process.uncharge_own(1); }`.
- **`kernel64/Cargo.toml`, `spawn-6` with `sched-14`:** two features, `x2apic` and `zero-ahead`. Keep both.
- **I. `sysinfo-1` after `main`'s later work:**
  - `devices.rs`: keep `main`'s screens self-test, then `sysinfo-1`'s `OFFERED.lock().push(...)`.
  - `abi`: call 74 (`MACHINE_INFO`) beside the calls 82 to 84: keep both.
  - `Makefile`: `APP_PROGRAMS` and `DISK_PROGRAMS += sysinfo`, `lsdev`: keep both.
- **Docs:** `docs/items/era-27.md` (`perf-loop-1`'s K159 row against the rows added since) and chapter 5. Take both edits.

## What the merged whole was checked with

Lines 1 to 21, with `sh-1` first and `hardfloat-1` after line 6, with C resolved (TheTaaJ and TheKernel):
- `cargo check --release` of the kernel for x86-64 and AArch64, and `cargo check --lib --tests` for the host: clean.
- `cargo check --release` of `user` and `libc` with `hardfloat-1`'s target (`RUSTC_BOOTSTRAP=1 -Zjson-target-spec`, as the Makefile gives): clean, apart from `hardfloat-1`'s own `play.rs` warning.
- `protocols`' tests: 42 passed. `tools/lanes-check.py`: passes.

D (`j57-5` and `shlib-11`, with the stub's images dropped) was checked the same way on its own: the kernel both ways, `user` and `libc`, all clean. F (with `idle-loop-1`) was checked with the kernel's `cargo check`, clean.

`sysinfo-1` (I), `spawn-6` and `perf-loop-1` were tried pair by pair only. Their conflicts are listed, not resolved in a tree.

The kernel embeds the user programs. The trial gave it empty files of their names, so no program was built. Nothing was booted.

## Each branch's boot tests for the night

From the journals, shortened.

| Branch | Boot tests |
|---|---|
| `spawn-1` | `schedbench64-test` (1, 2, 4 CPUs): the `spawn steps` line; by hand, `schedbench load /clang --version` |
| `spawn-2` | `boot64-test`; by hand, `TAAJ_SPAWN_TIMES=1` gives a `spawn times` line per start and `[init] spawn times` in the log |
| `spawn-3` | `libc-test` (imaged-test), `tcc64-test`, `libmake64-test`, `boot64-test` |
| `shlib-1` | `make idl-check` |
| `imaged-1` | `imaged64-test`, `aarch64-imaged-test`: `chello: not dynamic`, `chello-interp: an image of N bytes`, `chello-pie: refused` |
| `shlib-2` | `imaged64-test`: `[imaged] linked /dynhello with libdyn.so ahead of time`, `dynhello: 42 from libdyn.so`; `libc-test` |
| `spawn-4`, `spawn-5` | `kernel64-test` (elf's page plan), `libc-test` (`imaged-share-test`); `imaged64-test`; `boot64-test` (every start takes the new plan) |
| `shlib-3` to `shlib-7` | `libc-test` (`imaged-link-test`, `symbols-test`); `imaged64-test`, `aarch64-imaged-test` (dyntls, constructors, RELRO, the unwinder) |
| `shlib-8`, `-10`, `-9`, `-11` | `libc-test` (`loaded-test`, `mem-test`); `imaged64-test`, `aarch64-imaged-test` (dlopentest: a late library, RTLD_NEXT, its thread-locals in 3 threads, `liblate.so` using libc.so's memcpy) |
| `smp-selftest` | `smp64-test`, `aarch64-test` (smp4, smp8): `threads ran on all N CPUs at once`; a `late, not stuck` line says the host was slow |
| `sysinfo-1` | `sysinfo64-test` (BIOS and UEFI), `aarch64-sysinfo-test`; `ahci64-test`, `nvme64-test`, `usb64-test`, `aarch64-pci-test` (the disks' new size) |
| `spawn-6` | `kernel64-test` both ways (`--features zero-ahead`); `schedbench64-test KERNEL64_FEATURES=zero-ahead` decides whether it stays on |
| `perf-loop-1` | `kernel64-test` (`perf::governor`); on a machine with a P-state table, the speed following the load |
| `k228-step0-note`, `night-checks-2` | none (a note; the runner) |
| With D merged | `j57-5`'s `cexec` (in the C programs' boot test) as before; and a program linked against libc.so exec'd (`imaged64-test`'s dynhello by `exec`, by hand): it must start from imaged's image |

## How it was tried

1. Throwaway worktrees under `~/scratch-taaj/trackA`, deleted after:
   - one of TheTaaJ and one of TheKernel, for lines 1 to 22 in order (`trial.sh`);
   - one pair of worktrees for the pair checks (`pair.sh`, `pairt.sh`).
2. Each line's kernel commit was merged into the kernel tree, then the branch into the TheTaaJ tree.
3. List files were kept both (`git merge-file --union`). Any other conflict was looked at, resolved by hand where this plan says it was, and the trial went on.
4. `cargo check` with the kernel worktree beside the TheTaaJ one.

No pushes from the trial, no builds beyond `cargo check`, no disk images, nothing in the first checkout.
