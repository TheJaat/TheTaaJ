# A stable toolkit, its lock, and a guide for app makers (toolkit-1)

*Journal entry #NNN · toolkit-1 (a detached merge with desktop-5, for its APP_PROGRAMS: bug 3), written on MaK-WSL (Track B), 2026-12-09, in the night of heavy development the user asked for. K275's first step. Based on `main` (`c0a3b1f3`), then merged with `desktop-5` (bug 3); nothing in it needs the terminal's or the shell's branches. Tested in one merge with `term-3` and `shell-6` in TheTaaJ-desktop (the tree whose build was there); they change none of its files.*

## Why

An application for TheTaaJ is built on `gui::widgets`, `gui::toolkit` and `taaj::app` (entries 231, 239). Nothing said which of their items an application may rely on, or warned when one changed: every change was free, and the only programs using them were TheTaaJ's own, fixed in the same branch. K275 asks for what the protocols have (entries 303, 304): a version, a promise of what is stable, and a check that fails on an incompatible change - and a guide to making a first application.

## What it is

- **`gui::toolkit::VERSION`**: (1, 0). The minor goes up when something is added to the stable interface, the major when anything in it is taken away or changed.
- **What is stable** (docs/app-guide.md): every public item of `gui::widgets`; of `gui::toolkit` `Button`, `Label`, `Press`, the text sizes, `VERSION` and the type `Theme`; `gui::text::Key`; every public item of `taaj::app`. **Not stable yet**: `Theme`'s fields and constructors (Track F's themes change them tonight), the window server's own drawing in `gui::toolkit`, the rest of `gui`.
- **`gui/toolkit.lock`**: the stable items, one line each, 202 lines - a function's signature, a struct's public field and its type, an enum's variant - under the version.
- **`gui/tests/toolkit_api.rs`**: reads the four source files as text (comments left out, strings' and characters' braces not counted), and fails when the items and the lock differ. It says what changed and which version it needs. `TOOLKIT_LOCK=write cargo test --test toolkit_api` writes the lock again, and refuses a version that does not fit the change (added: minor; taken away or changed: major; nothing: the same).
- **docs/app-guide.md**: making a windowed application step by step - the pieces, the program, its manifest, putting it on the disk, testing it, what is stable and how it is kept, its history.
- **`greet`** (`user/src/bin/greet.rs`, `user/manifests/greet.manifest`, on the disk): the guide's example, its comments numbered as the guide's steps. A field, a button, a greeting.
- **`edit64-test`** (TheKernel's `edit-test.sh`) starts `greet`, types "Ada", Ctrl+J, and checks "[greet] Hello, Ada!" and "[greet] closed" on Escape.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How the interface is read | The sources as text, by a test | rustdoc's JSON (nightly only, and slow); `cargo public-api` (a tool from outside, and the network) |
| Where the check runs | A `cargo test` in `gui/`, which every host test run includes | A new `make` target: one more thing to remember to run |
| What an enum's change is | A variant added is a major change | A minor one: an application's `match` on `AppEvent` or `FormEvent` stops building |
| The theme | The type stable, its fields and constructors not | All of it stable: Track F's `desktop-4` and `desktop-5` are changing it tonight, and every change would need a major version |
| The example | A new small program, `greet` | `calc` or `settings` as the example: bigger than a first app should be, and written before the guide |
| A program in the panel's menu | Not from its manifest yet (the display's list) | Changing the display's menu: Track F's file tonight |

## Bugs

### 1. Methods ended at the first comma

- **Evidence.** The first version of the reader put `Form::pub fn new(widgets: Vec<Widget>) -> Form {` together with the next lines into one item.
- **Cause.** Inside a block it took everything at depth 1 as a field or a variant, which ends at a comma. An impl's methods end at their bodies, as top-level items do.
- **Fix.** Fields and variants (a struct's, an enum's) end at their comma; an impl's methods at their body or `;`.
- **Proof.** `the_interface_is_read_whole`: `widgets: Form::pub fn new(widgets: Vec<Widget>) -> Form` is read.

### 2. The first lock could not be written

- **Evidence.** `TOOLKIT_LOCK=write` refused: "added - the minor version must go up (now 1.0)", listing every item.
- **Cause.** The first lock is empty, so everything is "added". 1.0 is right for the first version.
- **Fix.** An empty lock takes the interface as it is.
- **Proof.** The lock written, then `cargo test --test toolkit_api` passes: 4 tests.

### 2. The lock did not know desktop-4's `Looks` (found by the kernel64-test sweep, 2026-12-10)

- **Evidence.** `make kernel64-test` on this branch's tip (816c3469) failed in `gui`'s `toolkit_api`: "added - the minor version must go up (now 1.0): `App.pub looks: Looks`, `Looks.pub contrast`, `Looks.pub light`, `pub struct Looks`".
- **Cause.** The lock was written (634af93f) before this branch merged desktop-5 (d4d46ca8), which brought desktop-4's `toolkit::Looks` and `App::looks`. The test after the merge was run only on what the merge was for (APP_PROGRAMS), not the whole `kernel64-test`.
- **Fix.** The version is 1.1 and the lock is written again, as the lock's own rule asks for an addition. The app guide's history has the row. desktop-9 (Track F), which every later branch of mine carries, already says 1.1 and lists `Looks` in its row, so the two agree when they meet.
- **Proof.** `cargo test` in `gui/`: `toolkit_api` 4 of 4, and the library's 140.
- **At merge: the two 1.1 locks must be identical, or the version goes up** (the coordinator's rule). They are not today: this branch's 1.1 adds only `Looks` and `App::looks`; desktop-9's 1.1 adds those and `Grid`, `GridOutcome`, `Label::draw_large`, `App::attention`, `notify`, `draw_with` and `next_until` (compared with `diff`, 2026-12-10). So if `toolkit-1` reaches `main` before desktop-9, desktop-9 must be **1.2** there: its `VERSION`, its lock written again (`TOOLKIT_LOCK=write`), and its history row split, with 1.1 for `Looks` and 1.2 for the rest. If they merge together, the merged lock is desktop-9's and stays 1.1, with this row folded into it. Track F (desktop-9's) is told.
- **Not merged forward:** every later branch carrying `toolkit-1` (term-8, term-11 to term-15, shell-9 to shell-14) has desktop-9's 1.1 lock, which already includes `Looks`, and passes. A merge of this fix into them would only conflict on the lock and the guide's row, and their side is the one to keep.

## How I checked it

- **`cargo test --test toolkit_api` in `gui/`**: 4 tests - the interface matches its lock; it is read whole (a free function, a method, a field, a variant with fields, an enum of `gui::text`, and what is left out); each kind of change needs its version; braces in strings and characters do not count.
- **The check fails when it should**: a parameter added to `Form::set_focus` by hand made it fail ("taken away or changed - the major version must go up (now 1.0): widgets: Form::pub fn set_focus(&mut self, index: usize)"), and it passed again when taken out.
- **`cargo test` in `gui/`**: every other test still passes.
- **edit64-test**, under the lock, on this branch's commits put on top of shell-6: greet opened, greeted Ada, closed.

- **Where the boot tests ran:** on this branch itself (its merge with desktop-5), in TheTaaJ-desktop, under the lock. edit64-test, aarch64-edit-test and gui64-test passed. Before that, one merge with term-3 and shell-6 passed boot64, gui64, edit64, aarch64, aarch64-gui and aarch64-edit; that merge still had the 14 MiB disks, which bug 3 replaced.

## Not done

- **GTK or Qt** on the display (K275's last part; after K216 and K230).
- **A C interface** to the toolkit.
- **An application's own menu entry** from its manifest.
- **`Theme` stable**: when the themes are done.

## For the coordinator

Item rows (on `spawn-1`) to get "Built on branch toolkit-1": **K275** (its first step: version, stability, the check, the guide, the example).

## Testing note

- `cargo test --test toolkit_api` in `gui/`: the toolkit's stable interface held to `gui/toolkit.lock`. After a deliberate change: raise `gui::toolkit::VERSION`, then `TOOLKIT_LOCK=write cargo test --test toolkit_api`.
- On TheTaaJ: `greet &`, type a name, Enter.
- `docs/app-guide.md` is the guide.### 3. The test disks had no room for greet with term-3 and shell-6

- **Evidence.** gui64-test and edit64-test, run on one merge of term-3, shell-6 and toolkit-1: `FAIL: disk-room: build/gui64.log.disk has 141 blocks free of 3072 (564 KiB) after its files; its tests need 192 at least (TEST_DISK_MIN_FREE)`.
- **Cause.** greet is 461 KB (113 blocks): every program that draws text carries the toolkit, the shaper and Unicode's tables. It was in `DISK_PROGRAMS`, so it went on every test disk, and the terminal and the shell grew on the other two branches. Without greet the merge had 254 blocks free.
- **Fix.** I first made every test disk 14 MiB. I took that back for the fix that already exists, on desktop-5 (Track F): an application goes in `APP_PROGRAMS`, onto the run disks and only onto the disks of the tests that use it. This branch is therefore a **detached merge with `origin/desktop-5`**, and TheKernel's toolkit-1 is merged with desktop-5's kernel (a42d973).
  - `APP_PROGRAMS += greet`;
  - edit64-test's and aarch64-edit-test's disks get greet, at 16 MiB (`BOOT_TEST_DISK_BLOCKS`), as desktop-5 did for audio64-test's player.

  **The merge night must take desktop-5 (and so desktop-3 and desktop-4 under it) before toolkit-1.** (The other existing fix, sysinfo-1's 16 MiB test disks, would have put greet on every disk.)
- **Proof.** edit64-test and aarch64-edit-test on the merge: see How I checked it.

## How I checked it

- **`cargo test --test toolkit_api` in `gui/`**: 4 tests - the interface matches its lock; it is read whole (a free function, a method, a field, a variant with fields, an enum of `gui::text`, and what is left out); each kind of change needs its version; braces in strings and characters do not count.
- **The check fails when it should**: a parameter added to `Form::set_focus` by hand made it fail ("taken away or changed - the major version must go up (now 1.0): widgets: Form::pub fn set_focus(&mut self, index: usize)"), and it passed again when taken out.
- **`cargo test` in `gui/`**: every other test still passes.
- **edit64-test**, under the lock, on this branch's commits put on top of shell-6: greet opened, greeted Ada, closed.

## Not done

- **GTK or Qt** on the display (K275's last part; after K216 and K230).
- **A C interface** to the toolkit.
- **An application's own menu entry** from its manifest.
- **`Theme` stable**: when the themes are done.

## For the coordinator

Item rows (on `spawn-1`) to get "Built on branch toolkit-1": **K275** (its first step: version, stability, the check, the guide, the example).

## Testing note

- `cargo test --test toolkit_api` in `gui/`: the toolkit's stable interface held to `gui/toolkit.lock`. After a deliberate change: raise `gui::toolkit::VERSION`, then `TOOLKIT_LOCK=write cargo test --test toolkit_api`.
- On TheTaaJ: `greet &`, type a name, Enter.
- `docs/app-guide.md` is the guide.
