# Merge plan: the terminal, shell and editor branches (Track B)

*MaK-WSL/sched (Track B), 2026-12-11. In the shape of `sched.md` (Track A) and `drivers.md` (Track E). It covers:*

- *what each branch brings from other lanes;*
- *the order;*
- *the conflicts found by trial merges and how to resolve each;*
- *the init request's flag bits, which three lanes share;*
- *each branch's night boot tests.*

Tried against `main` at c0a3b1f37 (TheKernel f077e10), with the branches as they were on origin on 2026-12-11. If any of them moves, run the trial again (see "How it was tried").

## The lane's branches: twelve tops

The lane has 61 unmerged branches: `term-1` to `-24`, `term-18-private`, `shell-4b` to `-17`, `shell-glob-1`, `shell-bytes-1`, `sh1-keys-1`, `edit-1` to `-9`, `lineedit-words`, `voice-1`, `j57-1` to `-6`, `cat-stall-3`, `desktop-19`, `reader-queue-term-1` and `chooser-edit-1`.

Most are one stack, each written on the one before it. Every one of them is inside one of the twelve tops below (checked with `git merge-base --is-ancestor`), so the night merges the twelve:

| Top | TheTaaJ | TheKernel | Brings of this lane | Brings of other lanes (unmerged on `main`) |
|---|---|---|---|---|
| `term-24` | 0bc3d8ae9 | 8d0e395 | `term-1` to `-24` (not `-18-private`), `shell-5` to `-17`, `edit-1` to `-7`, `lineedit-words`, `voice-1` | Track F: `desktop-3` to `-8`, `-10`, `-11`, `ime-1`, `-2`, `gl-1`, `-2`, `gpu-2`, `browse-1` to `-3`, `hardfloat-1`, `focus-check-1`, `docs-ch15-quotes`, `stop-1`, `-2`. TheJat-WSL: `sh-1`, `text-1`, `lanes-1` |
| `edit-9` | f875a248b | 16de2f5 | `edit-8`, `-9` (on `edit-7`) | as `term-24` |
| `sh1-keys-1` | 3f529a86a | ad25cab | (on `shell-17`) | TheJat-WSL: `watch-sweep-1`, `smallfiles-1` to `-3` |
| `term-18-private` | 10b5eba14 | 9fc7ec2 | (on `term-18`) | TheJat-WSL: `settings-private-1` |
| `desktop-19` | 72fc49841 | 15d7af4 | `desktop-19` (K204's rest, written for Track F's lane) | Track F: `desktop-12` to `-18`, `search-1`, `browse-plan-1` |
| `reader-queue-term-1` | f55a7058a | 5f256ba | the terminal's half of K127's queue | Track F: `reader-queue-1`, `ime-3`, `-4`, `touch-1` |
| `chooser-edit-1` | ebb4b3f90 | 3002e9c | `edit` through the file chooser (K279's rest) | Track F: `chooser-1`, `paint-1`, `video-1`, `layouts-1` (and `desktop-19`, `reader-queue-1`) |
| `j57-6` | 7f2634988 | 6d11f8d | `j57-1` to `-5`, and `-6`: the fix found by this trial (below) | none |
| `cat-stall-3` | 2ce39aaa2 | dfb10ef | `cat-stall-3` | Track D: `cat-stall-1`, `-2` |
| `shell-glob-1` | a05bb3695 | b68b971 | `shell-glob-1` | none |
| `shell-4b` | f7700aa42 | 2b8ebf9 | `shell-4b` (J84: `&` in scripts) | none |
| `shell-bytes-1` | f12dc0401 | 71d0cb1 | `shell-bytes-1` | TheJat-WSL: `sh-fixes-1`, `-2` |

**Track F's and TheJat-WSL's branches in this list** come in with the first top that carries them. If their own plans merge them first, the tops bring only this lane's commits. Their conflicts below are then the same, met in the other order.

## The order

| # | Branch | On | Conflicts (kernel / TheTaaJ), against the lines before it |
|---|---|---|---|
| 1 | `term-24` | main (main already merged in) | none: a fast-forward |
| 2 | `edit-9` | `edit-7` | none |
| 3 | `sh1-keys-1` | `shell-17`, `watch-sweep-1` | the `kernel` pointer only (set to the kernel merge) |
| 4 | `term-18-private` | `term-18`, `settings-private-1` | the pointer only |
| 5 | `desktop-19` | `desktop-18` | kernel: `abi/src/lib.rs` (A), `gui-test.sh` (B); TheTaaJ: `display.idl`, `abi.lock`, the generated protocol files (C), rows (D) |
| 6 | `reader-queue-term-1` | `reader-queue-1` | kernel: `abi/src/lib.rs` (A); TheTaaJ: `gui/src/protocol.rs`, `counter.rs`, `edit.rs`, `ime.rs` (E), C, D |
| 7 | `chooser-edit-1` | `chooser-1` | TheTaaJ: `user/src/bin/edit.rs` (F), `protocol.rs`, `counter.rs`, `ime.rs` (G), `era-19.md`, `using-taaj.md`, `tools/fuzz.sh` (H), D |
| 8 | `j57-6` | `j57-5` | the pointer only |
| 9 | `cat-stall-3` | `cat-stall-2`, `-1` | rows only (D) |
| 10 | `shell-glob-1` | main | TheTaaJ: `user/src/bin/shell.rs` (I), the book's quotes (J) |
| 11 | `shell-4b` | main | kernel: `pipe-test.sh` (K); TheTaaJ: `Makefile`, `libc/src/sh.rs`, `libc/src/sh_system.rs` (K) |
| 12 | `shell-bytes-1` | `sh-fixes-2` | the book's quotes (J) |

**Why the tops and not the 61 branches one by one.** The stack goes back and forth between the terminal, the shell and the editor. For example, `edit-6` is on `term-18`, and `term-19` is on `edit-7`. Each branch already merged the one under it, and resolved what that brought. If the runner must merge one item at a time, the order is the stack's own: each branch after the one it is on, as `git merge-base` gives it.

**`j57-6` in place of `j57-5`.** `j57-6` is `j57-5` with one commit on top, in TheKernel and in TheTaaJ. The trial merged `j57-5`; `j57-6` changes only `Run::decode` and adds a test in `abi`, which no other line touches.

## The conflicts, and how to resolve them

Everything not named here merged by itself. `docs/who-does-what.md` takes `tools/merge-rows.py`'s merge, except the "Now" rows (D).

- **A. `abi/src/lib.rs`, `display`'s message numbers (lines 5 and 6).** `term-18` took 25 (`DIRECTORY`), `desktop-18` took 24 (`REDUCE_MOTION`) and `touch-1` took 26 (`TOUCH`). Keep all three, in number order. No number is used twice.
- **B. `kernel64/scripts/gui-test.sh` (line 5).**
  - The lane's terminal branches changed the waits to `next:`, a wait for a line after the last key; `see:` takes any earlier line. Track F's `desktop-12` and `-13` and this lane's `desktop-19` added steps with `see:`.
  - First hunk: keep the terminal side's two lines (with `next:`). Then, in place of its `ctrl-esc next:menu,opened esc next:menu,closed`, put `desktop-12`'s comment and its two menu-search lines.
  - Second hunk: keep the terminal side's `counter` line (`next:[counter],has,the,focus ... next:focus:,window,1`). Then put `desktop-19`'s comment, `display contrast on`, the crash, the focus moves and `display contrast off`, then `desktop-12`'s `calc` and `desktop-13`'s wallpaper.
  - In `desktop-19`'s lines, after the crash, make the waits `next:`: `alt-tab next:focus:,window,6 alt-tab next:focus:,window,7,"terminal"` and `alt-tab next:focus:,window,6 shift-equal next:[counter],key,+`. A `see:focus:,window,6` would be satisfied by the line from before the crash.
  - Checked with `bash -n`. The checks after the boot merged by themselves.
- **C. `idl/display.idl`, `idl/abi.lock` and the files generated from them (lines 5 and 6).**
  - Keep both sides' requests in `display.idl` (ReduceMotion 24, Directory 25, Touch 26), each with a blank line after it, and both sides' lines in `abi.lock`.
  - Do not resolve `protocols/include/taaj/display.h`, `protocols/src/display.rs` and `docs/protocols/display.md` by hand. Take either side, then run `make idl`, which writes them again. `idl check` and the C headers' check passed on the merged whole.
- **D. `docs/who-does-what.md`'s "Now" rows (lines 5 to 7 and 9).** `merge-rows.py` merges only item rows.
  - The `MaK-WSL/desktop` row:
    - at line 5, take `desktop-19`'s;
    - at line 6, write both sides' added sentences (`desktop-19`'s, and `ime-3`'s to `reader-queue-1`'s), with both names in the row's list of branches;
    - at line 7, take `chooser-edit-1`'s, which already has all of them.
  - Keep the `MaK-WSL/sched` row that `main`'s side added, and, at line 9, Track D's `cat-stall` rows.
- **E. Window event 19 and 20 (line 6).** `reader-queue-1` made 19 `SPEAK_AFTER`; `desktop-19` made 20 `REDRAW`.
  - In `gui/src/protocol.rs`, keep both constants, `SPEAK_AFTER: u8 = 19` and `REDRAW: u8 = 20`, and drop `desktop-19`'s comment "19 is SPEAK_AFTER, not merged yet".
  - In `counter.rs`, `edit.rs` and `ime.rs`, keep `desktop-19`'s `Event::Redraw` arm, then `reader-queue-1`'s catch-all line, which has `Event::SpeakAfter(_)` in it.
- **F. `user/src/bin/edit.rs` (line 7): the editor's `main`.** `edit-3` added `edit +LINE[:COLUMN] FILE` and `edit FILE:LINE[:COLUMN]`. `chooser-edit-1` added `edit` with no FILE, and moved reading the file into `open_given`. Five hunks:
  1. The header comment: `//! edit [FILE] - a text editor in a window.`, then `edit-3`'s two lines about the place.
  2. `edit-3`'s argument parsing: drop it here; it goes into the arm below.
  3. In `chooser-edit-1`'s match, replace the `[name]` arm with one `[name] | [_, name]` arm:
     - with two arguments, read the place with `gui::text::place_argument` (refused as before);
     - then the file service, `edit-3`'s FILE:LINE split (`is_file`, `split_place`) and `files.resolve`;
     - then `open_given(&files, name, &path, place, &mut editor)`, giving `(String::from(name), Some(files), Some(path))`.

     `open_given` takes `place: Option<(usize, Option<usize>)>` and, after the "opened" line, does `edit-3`'s `go_to_place`, `take_action` and "opened at line" log. So a new file is not moved, as before. The usage line becomes `usage: edit [[+LINE[:COLUMN]] FILE]`.
  4. The glyphs and the `Edit` value: take `chooser-edit-1`'s (the built-in glyphs without a file service; `asked`, `open_warned`) and its `run` function. The loop after it merged by itself.
  5. The event arms: add `chooser-edit-1`'s `Event::Chosen` arm after `desktop-19`'s `Event::Redraw` arm.

  `user` checks clean for x86-64 and AArch64 after it. `chooser-test.sh` and `edit-test.sh` exercise both halves on the night.
- **G. `protocol.rs`, `counter.rs`, `ime.rs` (line 7).** Keep `CHOSEN: u8 = 21` after `REDRAW`. For the catch-all lines, take `chooser-edit-1`'s, which add `Event::Chosen { .. }`.
- **H. Lists and documents (line 7).**
  - `docs/items/era-19.md`: `chooser-1`'s K279 row goes last in K127's table, then the sections `main`'s side added after it.
  - `docs/using-taaj.md`: one paragraph, `**`edit [FILE]`** (or `edit +LINE[:COLUMN] FILE`, or `edit FILE:LINE[:COLUMN]` ...: opened there) - ...`, then `chooser-edit-1`'s text.
  - `tools/fuzz.sh`'s seeds: keep `edit-8`'s `pattern)` case, close it with `;;`, then `video-1`'s `avi)` case. A keep-both leaves the first case open. Checked with `bash -n`.
- **I. `user/src/bin/shell.rs` (line 10).** In `files:`, keep `shell-glob-1`'s `taaj::with_mounts(Files::new(files), mount, false)` and its comment, then the other side's `command_watches: RefCell::new(Vec::new()),`.
- **J. The book's quotes (lines 10 and 12).**
  - The two sides renumbered the same quote (`user/src/lib.rs:...` and `taajfs/src/volume.rs:...` in chapters 6, 7 and 10). Neither side's numbers are right after the merge. Count them again in the merged file: find the quote's first lines.
  - The trial did this with a small script, not committed. Its results were 1587, 1457, 1413 and 1456 in `user/src/lib.rs`, and 4316, 3392 and 3349 in `volume.rs`.
  - **Generally:** after the twelve lines, 276 of the book's 890 quotes no longer start at the line they name. On `chooser-edit-1` alone it is 109 of 754, counting only quotes right before their code. Renumbering the whole book is a step for after the night, on the merged `main`.
- **K. `shell-4b` (line 11) against TheJat-WSL's `sh-1` (line 1).** `shell-4b` (J84: `&` in scripts) was written on `main`, before `sh-1` (the rest of POSIX's builtins).
  - `pipe-test.sh` (TheKernel):
    - `sh-1`'s side still checks that `sh -c 'a &'` is refused (the `missing` part). Drop that line and its three checks.
    - Keep the `posix` part and its checks, then add `shell-4b`'s `background` part and its checks.
  - `Makefile`: `C_KEYS` is `sh-1`'s side's (it types `cexec`). `EXPECT_C` is that side's with `shell-4b`'s four lines added after `^bgecho`: `^waited 0`, `^bgstatus 1`, `^unknown 127`, `^jobs a`.
  - `libc/src/sh.rs`: `SPECIAL` is `sh-1`'s 18. `REGULAR` is `sh-1`'s 16 plus `"wait", "jobs"` (18), with `shell-4b`'s comment saying why.
  - `libc/src/sh_system.rs`: keep both sides' methods. The `}` closing `cpu_times` is shared and must be written again between them (as in `sched.md`'s A). `libc` checks clean after it, and `sh.rs`'s host tests compile (`rustc --test`).

## The init request's flag bits (the coordinator's question)

`abi::init::Run` is init's start request: two header bytes, `kind` and `flags`, then the texts. `flags` is the startup handles' bits 0 to 7 (`startup::STDOUT` to `SCREEN`), which init checks against what it hands out. So `flags` has no bit to spare. `kind` holds what to start in its low two bits, and flags for the request in the rest.

| `kind` bit | Name | Claimed by | Merged? | Taken off in `what()` / `decode` |
|---|---|---|---|---|
| 0x01, 0x02 | `BUILT_IN` (1), `IMAGE` (2), a value, not flags | `main` | yes | (what is left) |
| 0x04 | `EXEC`: the asker's ticket comes last (J57) | `j57-5`, `j57-6` (Track B) | no | `what()` since `j57-5`; `decode` since `j57-6` |
| 0x08 | `STOPPED`: start it stopped, for the asker to debug (K262) | `debug-init-stopped` (Track D); also carried by `arch-loongarch64` | no | both, on its branch |
| **0x08** | **`GROUP`: a group of processes comes with it (K100)** | **`sched-18`, used by `sched-20` (Track A)** | no | both, on its branch |
| 0x10 | `LOG` | `main` | yes | both |
| 0x20 | `DESCRIPTORS` | `main` | yes | both |
| 0x40 | `ENVIRONMENT` | `main` | yes | both |
| 0x80 | `REPLY` | `main` | yes | both |

Found by searching every unmerged TheKernel branch's `abi/src/lib.rs` for constants in `pub mod init`: no other branch adds one.

- **The clash.** `STOPPED` and `GROUP` are both 0x08. Track D claimed 0x08 first: `j57-5`'s `EXEC` comment, and mailbox entry 158, name it Track D's. Merged as they are, a request with a group would also be taken as one to start stopped, and the reverse.
- **No bit of `kind` is free once all three are in.** The kinds use 0x01 and 0x02, and the flags 0x04 to 0x80.

**Proposal: GROUP moves out of `kind` into a wider `flags`.** `flags` is already "which startup handles come with it", and `startup::GROUP` is a startup handle bit (1 << 10), as `DESCRIPTORS` (1 << 8) and `LOG` (1 << 9) are.

- Make `Run.flags` a `u16`, written little-endian, so the header is three bytes: `kind`, then `flags`.
- An asker with a group sets `startup::GROUP` in `flags`, and init lets that bit through its check of `flags`. The group is the handle after the startup handles', as now.
- `GROUP` goes out of `kind`. `Run::what()` and `decode` take off `EXEC` and `STOPPED` only.
- This changes `Run::encode`/`decode` and the four places that write a `Run`: `libc/src/spawn.rs`, `user/src/start.rs`, `user/src/bin/shell.rs` and `user/src/bin/fuzz.rs` (all `abi::init::Run { ... }` values, so the compiler finds each), plus `abi`'s Run tests. Init and every program are built from one tree, so no older writer has to be read.
- It frees no bit of `kind`. It does give the startup handles' bits 8 to 15 a place, which is where any later flag of this kind should go.

**The other way:** a third header byte for request flags, with `GROUP` its 0x01. That costs the same changes and leaves `kind` and `flags` as they are, but it puts a startup handle's bit somewhere other than with the others.

Either way it is `sched-18`'s change. **Not made here: Track A's, on the coordinator's word.** With it, line A of the cross-lane table below no longer needs `what()` to take `GROUP` off.

## Other lanes' branches that meet this lane

Each was tried alone on top of lines 1 to 12 (`j57-5` at line 8), then taken off again.

| Branch | Whose | Meets | What happens |
|---|---|---|---|
| `sched-20` (with `sched-17`, `-18`) | Track A | `j57-3` to `-5`; `shell.rs` | **L.** Checked: kernel for x86-64, AArch64 and the host tests; `user`; `libc` |
| `sched-23` (with `sched-7`) | Track A | `j57-4`, `-5` | **M.** Checked as `sched-20` |
| `debug-kernel-2` (with `debug-kernel-1`) | Track D | `j57-4`, `-5` | **N: not mechanical**, not resolved in the trial |
| `debug-init-stopped` (on `debug-kernel-1`) | Track D | `j57-5`; `sched-18` | the same files as N, and the 0x08 clash above |
| `shlib-8` (Track A's spawn and shared-library stack) | Track A | `j57-3` to `-5`; `init.rs`, `libc/src/spawn.rs` | **O: not mechanical**, not resolved in the trial; for Track A's own plan of that stack |
| `reader-queue-1` | Track F | line 6 | nothing more: line 6 brings it |
| Track F's `desktop-12` to `-18`, `chooser-1` and the rest | Track F | lines 1 and 5 to 7 | the conflicts above (A to H) |

- **L. `sched-20` on the lane:**
  - `abi/src/lib.rs`: the call lists (85 and 86 J57's, 87 `SCHED_GROUP_CREATE`): keep both.
  - `Run::what()` / `is_exec()`: the hunk shares lines. Write `what()` as `self.kind & !(REPLY | ENVIRONMENT | DESCRIPTORS | LOG | EXEC | GROUP)` (or without `GROUP` once it moves, as proposed), and keep `is_exec()` and `has_group()` as two functions. A plain keep-both does not compile.
  - `kernel64/src/ipc.rs`: the `Object` variants (`ExecTicket`, `Prepared`; `SchedGroup`): keep both. At the start, `*loaded.started_by.lock() = started;` (j57-4's, already an `Option`), then `sched-18`'s `loaded.set_sched_group(group);`.
  - `user/src/bin/init.rs`: the handle count. Keep both `+ usize::from(run.is_exec())` and `+ usize::from(run.has_group())`.
  - **Not a textual conflict, but needed** (in `j57-3`'s journal): in `process::prepare`, first line, `loaded.set_sched_group(requester.sched_group().sibling());`, so that an exec's new record is in the requester's group family.
  - `user/src/bin/shell.rs` (`sched-20`'s job groups in `run_commands`) merged by itself.
- **M. `sched-23` on the lane:**
  - `kernel64/src/threads.rs`: the `Thread` fields (`execing`; `robust_list`): keep both. The `Thread { ... }` value then has both, `execing: false, robust_list: 0,`.
  - **Not a textual conflict, but needed** (in `j57-5`'s journal): two calls to `crate::futex::release_robust()` in `process.rs`:
    - in `exec`, step 3, before `old.close_all_handles();`;
    - first in `stop_if_killed`'s exec-stopping `.map(|process| { ... })` closure.
- **N. `debug-kernel-2` on the lane (Track D's, its journal's merge note).**
  - `abi`: `EXEC` (0x04) and `STOPPED` (0x08) both. `what()` and `decode` take both off; `is_exec()` and `stopped()` stay two functions. `SPAWN_HANDLES_MAX = 16` (`main`'s side, K204) and `debug-kernel-1`'s `SPAWN_STOPPED`: keep both.
  - `ipc.rs`: the exec's early return (`process::prepare`) first, then `if stopped { crate::debug::stop_at_entry(...) }`. An exec is never started stopped.
  - `debug.rs`, two hunks: `debug-kernel-2` rewrote `checkpoint` around `stop_here` and the steps, and made `pending` a list. j57-4's rule has to be written into the new code, as `debug-kernel-2`'s journal says:
    - `checkpoint`/`stop_here` neither stop a thread nor keep it stopped while `process.must_stop()`;
    - `debug::call`, and STEP, are refused with `Interrupted` while the target is not `debuggable()`.

    `j57-4`'s `detach_all` gives way to Track D's `detach`, which J57's exec calls. It sets `pending = None`, and `pending` is a `Vec` on their side.
  - **Proposal**, as `drivers.md`'s S: a small branch before the night, `debug-kernel-2-j57`. That is `debug-kernel-2` with `j57-6` merged and this done, by Track D, with its `stepcheck` and the exec tests on the host. The night's merge is then mechanical.
- **O. `shlib-8` on the lane.**
  - Mechanical:
    - `abi` (calls 82 to 84 shlib's, 85 and 86 J57's: keep both);
    - `syscall.rs` (the list: keep both);
    - `memory_object.rs` (`on_free` from Track F's GPU work and `parts` from `spawn-5`: keep both fields, in all six places);
    - `abi.lock` (keep both).
  - Not mechanical:
    - `process.rs`: `charge_own` against `prepaid`. Write `if !prepaid && !process.charge_own(1)`, with the uncharge under `!prepaid`.
    - `libc/src/spawn.rs`: an exec of a program linked against shared libraries must pass `prepared(...)`'s image, as a spawn does. So the exec path calls `ask_init(..., image, ..., exec)`.
    - `user/src/bin/init.rs`: the `named` count is counted again. In the start's dispatch, `(Some(ticket), image) => taaj::prepare_exec(...)` is kept beside `shlib-8`'s timing.
  - With the `Mapping::Image` note in `j57-4`'s journal (image mappings dropped with the stub's), this is for Track A's spawn plan, not this night.

## What the merged whole was checked with

The trial ended with lines 1 to 12 merged (`j57-5` at line 8) and A to K resolved (TheTaaJ, and TheKernel at the merge of every line's kernel). It was then checked with:

- `cargo check --release` of the kernel for x86-64 and AArch64 (`aarch64-unknown-none-softfloat`), and `cargo check --lib --tests` of its library for the host: clean. The programs it includes were empty files in the throwaway tree.
- `cargo check --release` of `user` (x86-64 hardfloat and `aarch64-unknown-none-softfloat`) and of `libc`: clean.
- `cargo check --tests` of `gui`, `pattern`, `script`, `fileserver`, `lineedit`, `input`, `protocols`, `image`: clean. `rustc --test libc/src/sh.rs` compiles.
- `idl check` and the C headers' check: pass (C).
- `tools/lanes-check.py`: passes.
- No conflict markers left in either tree (`git grep`).

L and M were each checked the same way (kernel three ways, `user`, `libc`): clean once resolved. N and O stopped at their conflicts.

**A bug found by the trial: `j57-6`.** Reading the three `Run` decoders side by side (L and N) showed that `j57-5`'s `Run::decode` did not take `EXEC` off. So every exec's request (`IMAGE | EXEC`) decoded as nothing, and init would have refused every libc `exec`. Fixed on `j57-6`, with a host test that fails without the fix. The details are in its journal.

No build, image or boot: those are the night's.

## Each branch's boot tests for the night

From the journals, shortened; the journal has the exact lines to look for.

| Line | Boot tests |
|---|---|
| 1 `term-24` (`term-1` to `-24`, `shell-5` to `-17`, `edit-1` to `-7`) | `gui64-test` and `aarch64-gui-test` (the terminal's codes, panes, zoom, links, 1003, OSC 7/8, the kept layout; `term-1` to `-24`); `boot64-test`, `aarch64-test`; `aarch64-keys-test` (`shell-9` to `-15`); `shell64-test` (`term-18`, `shell-17`); `edit64-test` (`edit-1` to `-7`, `lineedit-words`); `languages64-test`, `aarch64-languages-test` (`term-14`); `speech64-test` (`voice-1`); and Track F's branches' own tests (their plan) |
| 2 `edit-9` | `edit64-test`; `tools/fuzz.sh run 600 pattern` if the night fuzzes (the new Unicode seeds) |
| 3 `sh1-keys-1` | `boot64-test`, `aarch64-test` |
| 4 `term-18-private` | `gui64-test` |
| 5 `desktop-19` | `gui64-test`, `aarch64-gui-test` (the crash step: `kept across the restart`, `high contrast on` again, `asked to draw again`, the focus on window 7) |
| 6 `reader-queue-term-1` | `speech64-test` |
| 7 `chooser-edit-1` | `chooser64-test` (step 6: `edit` saves `/untitled.txt` and opens it through the chooser), `edit64-test` (`edit FILE`, `+LINE`, `FILE:LINE`, unchanged), `languages64-test` |
| 8 `j57-6` (`j57-1` to `-6`) | `boot64-test` (the C programs: `cexec`), `spawn64-test`, `services64-test`, the signals tests, `debug-test`; every program start passes the changed code, so the whole `test64` |
| 9 `cat-stall-3` | `boot64-test` (a typed line put back, not lost) |
| 10 `shell-glob-1` | `mnt64-test`, `aarch64-mnt-test` (`echo /mnt/*`, `cd /mnt`), `boot64-test` |
| 11 `shell-4b` | `pipe64-test` (the `background` part: `bg`, `waited 0`), `boot64-test` (the C programs: `waited 0`, `bgstatus 1`, `unknown 127`, `jobs a`) |
| 12 `shell-bytes-1` | `boot64-test`, `pipe64-test` |

## How it was tried

1. In a throwaway directory, `~/scratch-taaj/trackB/trial` (deleted after), make a detached worktree of TheTaaJ at `origin/main`, with a TheKernel worktree at `main`'s kernel in its `kernel/`.
2. For each line, merge that branch's kernel commit into the kernel worktree, then the branch into TheTaaJ, and set the `kernel` pointer to the kernel merge. The rows take `merge-rows.py`'s merge (the clone's `merge.rows` driver).
3. A file that conflicted stopped the line. It was resolved by hand as above and committed, and the trial went on. The tree after line 12 was kept as the base.
4. Each branch of the cross-lane table was merged alone on that base, its conflicts listed, resolved where they are mechanical and checked, then reset to the base.
5. `cargo check` as above. The kernel's included programs were empty stand-ins, and the protocol files were generated with `tools/idl`.

No pushes from the trial, no builds beyond `cargo check`, no disk images, nothing in the first checkout.
